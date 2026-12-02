//! One stored direct photo, reuploaded before the distinct FILE forward request.
use super::*;
use crate::protocol::photo_forward as wire_forward;

#[allow(clippy::too_many_arguments)]
async fn authorize_destination(
    client: &reqwest::Client,
    session: &VerifiedSession,
    policy: &std::sync::RwLock<privacy::Projection>,
    request: &super::super::forward::ForwardRequest,
    requests: &mpsc::Sender<Authorization>,
    cancel: &AtomicBool,
    id: u64,
    final_dispatch: bool,
) -> Result<(Option<Vec<u8>>, Option<u64>)> {
    let proof = tokio::select! { biased;
        _=cancelled(cancel)=>anyhow::bail!("Photo forward cancelled"),
        result=super::super::forward::verify_photo_forward_group(client,session,policy,request)=>result?,
    };
    // The actor checks the complete direct-source encryption snapshot and
    // durable intent while continuing to service incoming pushes.
    let canonical = authorize(requests, cancel, id, final_dispatch).await?;
    let visibility = proof
        .as_ref()
        .map(|proof| proof.photo_visibility(session.account_id(), request, policy))
        .transpose()?;
    Ok((canonical, visibility))
}

fn resource_size(urls: &wire_photo::PhotoUrls, prepared_bytes: u64) -> Result<u64> {
    // The authenticated upload completion's primary fileSize is authoritative;
    // hdSize describes another rendition and must not substitute for it.
    let size = urls.file_size.unwrap_or(prepared_bytes);
    anyhow::ensure!(
        (1..=MAX_PHOTO_FORWARD_BYTES).contains(&size),
        "Photo resource size is unsupported"
    );
    Ok(size)
}

pub(super) async fn progress_event(
    events: &Events,
    request: &super::super::forward::ForwardRequest,
    p: Progress,
) -> Result<()> {
    events
        .emit(LiveEvent::PhotoForwardProgress {
            account_id: events.account.clone(),
            request_id: request.request_id,
            source_thread: request.source_thread.clone(),
            source_message_id: request.source_message_id.clone(),
            target_thread: request.target_thread.clone(),
            phase: p.phase,
            uploaded: p.uploaded,
            total: p.total,
        })
        .await
}
pub(super) async fn finished(
    events: &Events,
    request: &super::super::forward::ForwardRequest,
    outcome: PhotoForwardOutcome,
) -> Result<()> {
    events
        .emit(LiveEvent::PhotoForwardFinished {
            account_id: events.account.clone(),
            request_id: request.request_id,
            source_thread: request.source_thread.clone(),
            source_message_id: request.source_message_id.clone(),
            target_thread: request.target_thread.clone(),
            outcome,
        })
        .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run(
    profile: Arc<Profile>,
    session: Arc<VerifiedSession>,
    db: DatabaseHandle,
    client: reqwest::Client,
    request: super::super::forward::ForwardRequest,
    cancel: Arc<AtomicBool>,
    progress: watch::Sender<Progress>,
    requests: mpsc::Sender<Authorization>,
    cache: Arc<Mutex<ResourceCache<wire_photo::PhotoUrls>>>,
    privacy: Arc<std::sync::RwLock<privacy::Projection>>,
) -> Outcome {
    let mut reserved = None;
    let mut dispatched = false;
    let mut acknowledged = false;
    let report = |phase, uploaded, total| {
        progress.send_replace(Progress {
            batch: None,
            phase,
            uploaded,
            total,
        });
    };
    let result: Result<String> = async {
        let account=session.account_id().to_owned();
        let (scope, id, target_thread)=(request.source_thread.clone(),request.source_message_id.clone(),request.target_thread.clone());
        let (id,source)=db.call_with(StorageOperation::PrepareOutgoing,move|s|s.reserve_photo_forward(&account,&scope,&id,&target_thread,now_ms())).await?;
        reserved=Some(id);
        authorize_destination(&client,&session,&privacy,&request,&requests,&cancel,id,false).await?;
        let source_target=Target::from_thread(&request.source_thread)?;
        let destination_target=Target::from_thread(&request.target_thread)?;
        tokio::select!{biased;_=cancelled(&cancel)=>anyhow::bail!("Photo forward cancelled"),result=super::super::forward::verify_media_forward_ttl(&client,&session,&source_target,&destination_target)=>{result?;}};
        let url=crate::app::media::thumbnail_url(&source.url).map_err(|_|WireError::Unsupported)?;
        // No account cookie or bearer data is sent to the CDN. Redirects are
        // disabled by the runtime client, and no remote URL comes from the UI.
        let bytes=tokio::select! { biased;
            _=cancelled(&cancel)=>anyhow::bail!("Photo forward cancelled"),
            result=async {
                let mut response=client.get(url).header("Accept","image/jpeg").send().await?;
                anyhow::ensure!(response.status()==reqwest::StatusCode::OK && response.headers().get(reqwest::header::CONTENT_RANGE).is_none(),"Photo source unavailable");
                anyhow::ensure!(response.content_length().is_none_or(|n|n>0 && n<=MAX_PHOTO_FORWARD_BYTES),"Photo source exceeds limit");
                let total=response.content_length().unwrap_or(MAX_PHOTO_FORWARD_BYTES);
                let mut bytes=Vec::new();
                while let Some(chunk)=response.chunk().await? {
                    anyhow::ensure!(bytes.len().saturating_add(chunk.len()) as u64<=MAX_PHOTO_FORWARD_BYTES,"Photo source exceeds limit");
                    bytes.extend_from_slice(&chunk);
                    report(FileTransferPhase::Preparing,bytes.len() as u64,total);
                }
                Ok::<_,anyhow::Error>(bytes)
            }=>result?,
        };
        let photo=super::super::photo::prepare_forward(profile,session.account_id().into(),request.target_thread.clone(),bytes,cancel.clone(),session.config().photo_limits).await?;
        let (_,visibility)=authorize_destination(&client,&session,&privacy,&request,&requests,&cancel,id,false).await?;
        let target=Target::from_thread(&request.target_thread)?;
        let route=session.config().photo_upload_route.ok_or(WireError::Unsupported)?;
        let root=match route {
            crate::protocol::bootstrap::PhotoUploadRoute::Photo=>root_for(&session,"up_file")?,
            crate::protocol::bootstrap::PhotoUploadRoute::File=>root_for(&session,"file")?,
            crate::protocol::bootstrap::PhotoUploadRoute::Original=>anyhow::bail!("Original photo forwarding is unsupported"),
        };
        let chunk_size=session.config().file_chunk_size;
        let count=photo.size_bytes().div_ceil(chunk_size as u64);
        let mut uploaded=0;
        let mut resource=None;
        report(FileTransferPhase::Uploading,0,photo.size_bytes());
        for index in 1..=count {
            anyhow::ensure!(!cancel.load(Ordering::Acquire),"Photo forward cancelled");
            let wanted=(photo.size_bytes()-uploaded).min(chunk_size as u64) as usize;
            let file=photo.0.file.try_clone()?;
            let offset=uploaded;
            let bytes=tokio::task::spawn_blocking(move||->Result<Vec<u8>>{let mut bytes=vec![0;wanted];file.read_exact_at(&mut bytes,offset)?;Ok(bytes)}).await??;
            let params=wire_upload::chunk_parameters(&target,"photo.jpg",photo.size_bytes(),id,session.imei(),index,count)?;
            let mut url=wire_photo::endpoint(&root,target.kind,session.client_type(),Some(route))?;
            url.query_pairs_mut().append_pair("params",&session.encrypt_payload(&serde_json::to_vec(&params)?)?);
            let boundary=format!("zalo-native-{id}-{index}");
            let mut body=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"chunkContent\"; filename=\"photo.jpg\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
            body.extend_from_slice(&bytes);body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            let cookie=session.authorization_cookie(&url).ok_or(WireError::Invalid)?;
            let payload=tokio::select!{biased;
                _=cancelled(&cancel)=>anyhow::bail!("Photo forward cancelled"),
                result=async{let response=client.post(url).header("User-Agent",session.client_type().user_agent().ok_or(WireError::Unsupported)?).header("Cookie",cookie).header("Content-Type",format!("multipart/form-data; boundary={boundary}")).body(body).send().await?;upload_response(response,&session).await}=>result?,
            };
            uploaded+=wanted as u64;
            report(FileTransferPhase::Uploading,uploaded,photo.size_bytes());
            match wire_photo::chunk_result(&payload)? {
                wire_photo::PhotoChunkResult::Continue=>anyhow::ensure!(index<count,"Missing photo resource completion"),
                wire_photo::PhotoChunkResult::Finished{photo_id,urls}=>{
                    anyhow::ensure!(index==count || payload.get("error_code").and_then(Value::as_i64)==Some(1),"Premature photo resource completion");
                    resource=Some((photo_id,urls));break;
                }
            }
        }
        report(FileTransferPhase::WaitingForResource,uploaded,photo.size_bytes());
        let (photo_id,urls)=resource.ok_or(WireError::Invalid)?;
        let urls=if let Some(urls)=urls{urls}else{
            tokio::time::timeout(Duration::from_secs(wire_upload::RESOURCE_TTL_SECS),async{
                loop {
                    anyhow::ensure!(!cancel.load(Ordering::Acquire),"Photo forward cancelled");
                    if let Some(urls)=cache.lock().ok().and_then(|c|c.get(&photo_id)){break Ok::<_,anyhow::Error>(urls)}
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            }).await??
        };
        let parameters=wire_forward::parameters(&target,id,session.imei(),&source.title,photo.width(),photo.height(),&urls,&source.reference,visibility)?;
        let content=wire_forward::content(&source.title,photo.width(),photo.height(),&urls)?;
        let account=session.account_id().to_owned();
        let resource_size=resource_size(&urls,photo.size_bytes())?;
        db.call_with(StorageOperation::PrepareOutgoing,move|s|s.photo_forward_resource(&account,id,&parameters,&content,resource_size)).await?;
        report(FileTransferPhase::Finalizing,uploaded,photo.size_bytes());
        let (source_ttl,target_ttl)=tokio::select!{biased;_=cancelled(&cancel)=>anyhow::bail!("Photo forward cancelled"),result=super::super::forward::verify_media_forward_ttl(&client,&session,&source_target,&destination_target)=>result?};
        let (canonical,final_visibility)=authorize_destination(&client,&session,&privacy,&request,&requests,&cancel,id,true).await?;
        anyhow::ensure!(visibility==final_visibility,"Photo forwarding visibility changed");
        let canonical=canonical.ok_or(WireError::Invalid)?;
        anyhow::ensure!(source_ttl.applies(&source_target) && target_ttl.applies(&destination_target),"Photo forwarding TTL proof expired");
        let body=url::form_urlencoded::Serializer::new(String::new()).append_pair("params",&session.encrypt_payload(&canonical)?).finish();
        let url=wire_forward::endpoint(root_for(&session,"file")?.as_str(),target.kind,session.client_type())?;
        anyhow::ensure!(!cancel.load(Ordering::Acquire),"Photo forward cancelled");
        dispatched=true;
        let payload=tokio::select! {biased;
            _=cancelled(&cancel)=>anyhow::bail!("Photo forward cancelled after dispatch"),
            result=authenticated_request(&client,&session,url,Some(body))=>result?,
        };
        let ack=wire_forward::ack(&payload,&target,id)?;
        acknowledged=true;
        let account=session.account_id().to_owned();
        let (message,_)=db.call_with(StorageOperation::PersistAck,move|s|{s.record_photo_forward_ack(&account,id,&ack)?;s.accept_photo_forward(&account,id)}).await?;
        Ok(message.id)
    }.await;
    match result {
        Ok(message_id) => Outcome {
            phase: FileTransferPhase::Accepted,
            accepted: vec![message_id],
            message: None,
            media_forward: Some(PhotoForwardOutcome::Accepted),
        },
        Err(error) => {
            let rejection = wire_error(&error)
                .is_some_and(|e| matches!(e, WireError::Service(_) | WireError::Authentication));
            if error.downcast_ref::<StorageContext>().is_some() {
                let _ = diagnostic(&error, LiveStage::Storage);
            }
            if let Some(id) = reserved {
                let account = session.account_id().to_owned();
                let confirmed = db
                    .call_with(StorageOperation::FailOutgoing, move |s| {
                        s.fail_photo_forward(&account, id, dispatched && !rejection)?;
                        s.confirmed_photo_forward(&account, id)
                    })
                    .await;
                if let Ok(Some(message_id)) = confirmed {
                    return Outcome {
                        phase: FileTransferPhase::Accepted,
                        accepted: vec![message_id],
                        message: None,
                        media_forward: Some(PhotoForwardOutcome::Accepted),
                    };
                }
            }
            let outcome = if acknowledged {
                PhotoForwardOutcome::AcceptedLocalFailure
            } else if dispatched && !rejection {
                PhotoForwardOutcome::Unknown
            } else if cancel.load(Ordering::Acquire) {
                PhotoForwardOutcome::Cancelled
            } else if rejection {
                PhotoForwardOutcome::Rejected
            } else {
                PhotoForwardOutcome::Unavailable
            };
            Outcome {
                media_forward: Some(outcome),
                phase: FileTransferPhase::Failed,
                accepted: Vec::new(),
                message: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn primary_upload_size_precedes_prepared_bytes_without_hd_guessing() {
        let make = |extra: Value| {
            let mut value = json!({"org":"https://synthetic.zdn.vn/photo.jpg","thumb":"https://synthetic.zdn.vn/thumb.jpg","hd":"https://synthetic.zdn.vn/hd.jpg"});
            for (key, value_extra) in extra.as_object().unwrap() {
                value[key.as_str()] = value_extra.clone();
            }
            wire_photo::PhotoUrls::from_value(&value).unwrap()
        };
        assert_eq!(
            resource_size(&make(json!({"fileSize":42,"hdSize":100})), 640).unwrap(),
            42
        );
        assert_eq!(
            resource_size(&make(json!({"hdSize":42})), 640).unwrap(),
            640
        );
        assert!(resource_size(&make(json!({"fileSize":0})), 640).is_err());
        assert!(resource_size(&make(json!({"fileSize":MAX_PHOTO_FORWARD_BYTES+1})), 640).is_err());
    }
}

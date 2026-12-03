//! One authenticated ordinary file, streamed and reuploaded before FILE forward.
use super::*;
use crate::protocol::file_forward as wire_forward;
use tokio::io::AsyncWriteExt;

pub(super) async fn progress_event(
    events: &Events,
    request: &super::super::forward::ForwardRequest,
    progress: Progress,
) -> Result<()> {
    events
        .emit(LiveEvent::FileForwardProgress {
            account_id: events.account.clone(),
            request_id: request.request_id,
            source_thread: request.source_thread.clone(),
            source_message_id: request.source_message_id.clone(),
            target_thread: request.target_thread.clone(),
            phase: progress.phase,
            uploaded: progress.uploaded,
            total: progress.total,
        })
        .await
}

pub(super) async fn finished(
    events: &Events,
    request: &super::super::forward::ForwardRequest,
    outcome: FileForwardOutcome,
) -> Result<()> {
    events
        .emit(LiveEvent::FileForwardFinished {
            account_id: events.account.clone(),
            request_id: request.request_id,
            source_thread: request.source_thread.clone(),
            source_message_id: request.source_message_id.clone(),
            target_thread: request.target_thread.clone(),
            outcome,
        })
        .await
}

async fn download(
    profile: Arc<Profile>,
    client: &reqwest::Client,
    source: &wire_forward::FileSource,
    cancel: &AtomicBool,
    report: impl Fn(FileTransferPhase, u64, u64),
) -> Result<Snapshot> {
    anyhow::ensure!(
        (1..=MAX_FILE_FORWARD_BYTES).contains(&source.size),
        "Unsupported file size"
    );
    let url = crate::app::media::thumbnail_url(&source.url).map_err(|_| WireError::Unsupported)?;
    // CDN requests deliberately have no account authorization. The shared
    // runtime client disables redirects and bounds request/body time.
    let mut response = tokio::select! { biased;
        _=cancelled(cancel)=>anyhow::bail!("File forward cancelled"),
        response=tokio::time::timeout(Duration::from_secs(15),client.get(url).header("Accept", "application/octet-stream").timeout(Duration::from_secs(300)).send())=>response??,
    };
    anyhow::ensure!(
        response.status() == reqwest::StatusCode::OK
            && response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .is_none(),
        "File source unavailable"
    );
    anyhow::ensure!(
        response
            .content_length()
            .is_none_or(|length| length == source.size),
        "File source size changed"
    );
    let file = tokio::task::spawn_blocking(move || anonymous_snapshot_file(&profile)).await??;
    let mut file = tokio::fs::File::from_std(file);
    let mut checksum = Md5::new();
    let mut size = 0u64;
    loop {
        let chunk = tokio::select! { biased;
            _=cancelled(cancel)=>anyhow::bail!("File forward cancelled"),
            result=tokio::time::timeout(Duration::from_secs(30),response.chunk())=>result??,
        };
        let Some(chunk) = chunk else { break };
        size = size
            .checked_add(chunk.len() as u64)
            .ok_or(WireError::Invalid)?;
        anyhow::ensure!(
            size <= source.size && size <= MAX_FILE_FORWARD_BYTES,
            "File source exceeds expected size"
        );
        for block in chunk.chunks(64 * 1024) {
            tokio::select! { biased;
                _=cancelled(cancel)=>anyhow::bail!("File forward cancelled"),
                result=file.write_all(block)=>result?,
            };
            checksum.update(block);
        }
        report(FileTransferPhase::Preparing, size, source.size);
    }
    let checksum = format!("{:x}", checksum.finalize());
    anyhow::ensure!(
        size == source.size && checksum.eq_ignore_ascii_case(&source.checksum),
        "File source checksum or size changed"
    );
    tokio::select! { biased;
        _=cancelled(cancel)=>anyhow::bail!("File forward cancelled"),
        result=file.flush()=>result?,
    };
    Ok(Snapshot {
        file: file.into_std().await,
        checksum,
        size,
    })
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
    cache: Arc<Mutex<ResourceCache>>,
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
        let (source_thread,source_id,target_thread)=(request.source_thread.clone(),request.source_message_id.clone(),request.target_thread.clone());
        let(id,source)=db.call_with(StorageOperation::PrepareOutgoing,move |store| store.reserve_file_forward(&account,&source_thread,&source_id,&target_thread,now_ms())).await?;
        reserved=Some(id);
        authorize_forward_destination(&client,&session,&privacy,&request,&requests,&cancel,id,false).await?;
        let source_target=Target::from_thread(&request.source_thread)?;
        let target=Target::from_thread(&request.target_thread)?;
        tokio::select! { biased;
            _=cancelled(&cancel)=>anyhow::bail!("File forward cancelled"),
            result=super::super::forward::verify_media_forward_ttl(&client,&session,&source_target,&target)=>{result?;},
        };
        let snapshot=download(profile,&client,&source.wire,&cancel,&report).await?;
        let(_,visibility)=authorize_forward_destination(&client,&session,&privacy,&request,&requests,&cancel,id,false).await?;
        let(file_id,url)=file_resource::upload(&client,&session,&target,&source.wire.file_name,id,&snapshot,&cancel,&cache,|phase,bytes|report(phase,bytes,snapshot.size)).await?;
        let parameters=wire_forward::parameters(&target,id,session.imei(),&source.wire,&url,&source.reference,visibility)?;
        let content=wire_forward::content(&source.wire,&url)?;
        let account=session.account_id().to_owned();
        db.call_with(StorageOperation::PrepareOutgoing,move |store|store.file_forward_resource(&account,id,&parameters,&content,&file_id)).await?;
        report(FileTransferPhase::Finalizing,snapshot.size,snapshot.size);
        let(source_ttl,target_ttl)=tokio::select! { biased;
            _=cancelled(&cancel)=>anyhow::bail!("File forward cancelled"),
            result=super::super::forward::verify_media_forward_ttl(&client,&session,&source_target,&target)=>result?,
        };
        let(canonical,final_visibility)=authorize_forward_destination(&client,&session,&privacy,&request,&requests,&cancel,id,true).await?;
        anyhow::ensure!(visibility==final_visibility,"File forwarding visibility changed");
        let canonical=canonical.ok_or(WireError::Invalid)?;
        anyhow::ensure!(source_ttl.applies(&source_target) && target_ttl.applies(&target), "File forwarding TTL proof expired");
        let body=url::form_urlencoded::Serializer::new(String::new()).append_pair("params",&session.encrypt_payload(&canonical)?).finish();
        let url=wire_forward::endpoint(root_for(&session,"file")?.as_str(),session.client_type(),target.kind)?;
        anyhow::ensure!(!cancel.load(Ordering::Acquire), "File forward cancelled");
        dispatched=true;
        let payload=tokio::select! { biased;
            _=cancelled(&cancel)=>anyhow::bail!("File forward cancelled after dispatch"),
            result=authenticated_request(&client,&session,url,Some(body))=>result?,
        };
        let ack=wire_forward::ack(&payload,&target,id)?;
        acknowledged=true;
        let account=session.account_id().to_owned();
        let(message,_)=db.call_with(StorageOperation::PersistAck,move |store|{store.record_file_forward_ack(&account,id,&ack)?;store.accept_file_forward(&account,id)}).await?;
        Ok(message.id)
    }.await;
    match result {
        Ok(message_id) => Outcome {
            phase: FileTransferPhase::Accepted,
            accepted: vec![message_id],
            message: None,
            media_forward: Some(FileForwardOutcome::Accepted),
        },
        Err(error) => {
            let rejected = wire_error(&error).is_some_and(|error| {
                matches!(error, WireError::Service(_) | WireError::Authentication)
            });
            if error.downcast_ref::<StorageContext>().is_some() {
                let _ = diagnostic(&error, LiveStage::Storage);
            }
            if let Some(id) = reserved {
                let account = session.account_id().to_owned();
                if let Ok(Some(message_id)) = db
                    .call_with(StorageOperation::FailOutgoing, move |store| {
                        store.fail_file_forward(&account, id, dispatched && !rejected)?;
                        store.confirmed_file_forward(&account, id)
                    })
                    .await
                {
                    return Outcome {
                        phase: FileTransferPhase::Accepted,
                        accepted: vec![message_id],
                        message: None,
                        media_forward: Some(FileForwardOutcome::Accepted),
                    };
                }
            }
            let outcome = if acknowledged {
                FileForwardOutcome::AcceptedLocalFailure
            } else if dispatched && !rejected {
                FileForwardOutcome::Unknown
            } else if cancel.load(Ordering::Acquire) {
                FileForwardOutcome::Cancelled
            } else if rejected {
                FileForwardOutcome::Rejected
            } else {
                FileForwardOutcome::Unavailable
            };
            Outcome {
                phase: FileTransferPhase::Failed,
                accepted: Vec::new(),
                message: None,
                media_forward: Some(outcome),
            }
        }
    }
}

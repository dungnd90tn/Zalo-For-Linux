//! Shared bounded ordinary FILE resource upload; never submits a message.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn upload(
    client: &reqwest::Client,
    session: &VerifiedSession,
    target: &Target,
    name: &str,
    id: u64,
    source: &Snapshot,
    cancel: &AtomicBool,
    cache: &Mutex<ResourceCache>,
    report: impl Fn(FileTransferPhase, u64),
) -> Result<(String, String)> {
    let root = root_for(session, "file")?;
    let chunk_size = session.config().file_chunk_size;
    let total = source.size.div_ceil(chunk_size as u64);
    let mut uploaded = 0u64;
    let mut resource = None;
    for index in 1..=total {
        anyhow::ensure!(!cancel.load(Ordering::Acquire), "File upload cancelled");
        let wanted = (source.size - uploaded).min(chunk_size as u64) as usize;
        let file = source.file.try_clone()?;
        let offset = uploaded;
        let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let mut bytes = vec![0; wanted];
            file.read_exact_at(&mut bytes, offset)?;
            Ok(bytes)
        })
        .await??;
        let parameters = wire_upload::chunk_parameters(
            target,
            name,
            source.size,
            id,
            session.imei(),
            index,
            total,
        )?;
        let mut url = wire_upload::endpoint(&root, target.kind, session.client_type(), true)?;
        url.query_pairs_mut().append_pair(
            "params",
            &session.encrypt_payload(&serde_json::to_vec(&parameters)?)?,
        );
        let boundary = format!("zalo-native-{id}-{index}");
        let filename = name.replace('"', "%22");
        let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"chunkContent\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
        body.extend_from_slice(&bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let cookie = session
            .authorization_cookie(&url)
            .ok_or(WireError::Invalid)?;
        let request = async {
            let response = client
                .post(url)
                .header("Cookie", cookie)
                .header(
                    "Content-Type",
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(body)
                .send()
                .await?;
            upload_response(response, session).await
        };
        let payload = tokio::select! { biased;
            _=cancelled(cancel)=>anyhow::bail!("File upload cancelled"),
            result=request=>result?,
        };
        uploaded += wanted as u64;
        report(FileTransferPhase::Uploading, uploaded);
        match wire_upload::chunk_result(&payload)? {
            wire_upload::ChunkResult::Continue => {
                anyhow::ensure!(index < total, "Missing file resource completion");
            }
            wire_upload::ChunkResult::Finished { file_id, url } => {
                anyhow::ensure!(
                    index == total || payload.get("error_code").and_then(Value::as_i64) == Some(1),
                    "Premature file resource completion"
                );
                resource = Some((file_id, url));
                break;
            }
        }
    }
    report(FileTransferPhase::WaitingForResource, uploaded);
    let (file_id, url) = resource.ok_or(WireError::Invalid)?;
    let url = if let Some(url) = url {
        url
    } else {
        tokio::time::timeout(Duration::from_secs(wire_upload::RESOURCE_TTL_SECS), async {
            loop {
                anyhow::ensure!(!cancel.load(Ordering::Acquire), "File upload cancelled");
                if let Some(url) = cache.lock().ok().and_then(|cache| cache.get(&file_id)) {
                    break Ok::<_, anyhow::Error>(url);
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await??
    };
    Ok((file_id, url))
}

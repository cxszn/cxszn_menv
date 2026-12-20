use cxszn_menv_ports::PortError;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::{redirect, StatusCode};
use serde::Deserialize;
use std::io::Read;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RELEASES: &str = "https://api.github.com/repos/cxszn/cxszn_menv/releases?per_page=100";
const DOWNLOAD: &str = "https://github.com/cxszn/cxszn_menv/releases/download";
const CDN: &str =
    "https://release-assets.githubusercontent.com/github-production-release-asset/1414329377/";
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) struct Release {
    pub(super) version: String,
    pub(super) prerelease: bool,
    pub(super) notes: String,
    pub(super) assets: Vec<(String, u64)>,
}

#[derive(Deserialize)]
struct Entry {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
}

pub(super) fn version_key(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.');
    let mut key = [0; 3];
    for number in &mut key {
        let part = parts.next()?;
        if !part.bytes().all(|b| b.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(key)
}

pub(super) fn latest() -> Result<Release, PortError> {
    let started = Instant::now();
    let client = client()?;
    select_latest(|page| {
        let url = if page == 1 {
            RELEASES.to_owned()
        } else {
            format!("{RELEASES}&page={page}")
        };
        let remaining = CHECK_TIMEOUT
            .checked_sub(started.elapsed())
            .ok_or_else(|| PortError::Platform("检查 GitHub 更新超时。".into()))?;
        request_bytes(
            client
                .get(url)
                .header("Accept", "application/vnd.github+json")
                .timeout(remaining),
            1..=4 * 1024 * 1024,
            &AtomicBool::new(false),
            &mut |_| {},
        )
    })
}

fn select_latest(
    mut page_bytes: impl FnMut(u32) -> Result<Vec<u8>, PortError>,
) -> Result<Release, PortError> {
    let mut best = None;
    let mut best_key = None;
    for page in 1..=10 {
        let entries: Vec<Entry> = serde_json::from_slice(&page_bytes(page)?)
            .map_err(|_| PortError::Platform("GitHub 发布列表格式无效。".into()))?;
        let last = entries.len() < 100;
        for entry in entries {
            let Some(version) = entry.tag_name.strip_prefix('v') else {
                continue;
            };
            let Some(key) = version_key(version) else {
                continue;
            };
            if entry.draft || best_key >= Some(key) {
                continue;
            }
            best_key = Some(key);
            best = Some(Release {
                version: version.to_owned(),
                prerelease: entry.prerelease,
                notes: plain_notes(entry.body.as_deref().unwrap_or_default()),
                assets: entry
                    .assets
                    .into_iter()
                    .map(|asset| (asset.name, asset.size))
                    .collect(),
            });
        }
        if last {
            return best
                .ok_or_else(|| PortError::Platform("GitHub 暂无可识别的 MEnv 发布版本。".into()));
        }
    }
    Err(PortError::Platform(
        "GitHub 发布列表过长，无法确定最新版本。".into(),
    ))
}

fn plain_notes(body: &str) -> String {
    let clean: String = body
        .chars()
        .filter(|ch| {
            *ch == '\n'
                || (!ch.is_control()
                    && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .collect();
    clean
        .lines()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            ![
                "<",
                "://",
                "authorization",
                "bearer ",
                "token",
                "password",
                "secret",
                "sig=",
                "ghp_",
                "github_pat_",
            ]
            .iter()
            .any(|marker| lower.contains(marker))
        })
        .flat_map(|line| line.chars().chain(['\n']))
        .take(2048)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(super) fn manifest(version: &str) -> Result<Vec<u8>, PortError> {
    request_bytes(
        asset(version, "menv-update.json")?.timeout(CHECK_TIMEOUT),
        1..=64 * 1024,
        &AtomicBool::new(false),
        &mut |_| {},
    )
}

pub(super) fn download(
    version: &str,
    file_name: &str,
    size_bytes: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<Vec<u8>, PortError> {
    if !(1..=super::MAX_ASSET_BYTES).contains(&size_bytes)
        || (file_name != super::file_name(version, true)
            && file_name != super::file_name(version, false))
    {
        return Err(PortError::Platform("MEnv 更新包名称或大小无效。".into()));
    }
    request_bytes(
        asset(version, file_name)?.timeout(Duration::from_secs(180)),
        size_bytes..=size_bytes,
        cancel,
        progress,
    )
}

fn asset(version: &str, file_name: &str) -> Result<RequestBuilder, PortError> {
    if version_key(version).is_none() {
        return Err(PortError::Platform("MEnv 更新版本号无效。".into()));
    }
    Ok(client()?.get(format!("{DOWNLOAD}/v{version}/{file_name}")))
}

fn client() -> Result<Client, PortError> {
    Client::builder()
        .https_only(true)
        .user_agent("MEnv-Update")
        .connect_timeout(Duration::from_secs(8))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() == 1
                && attempt.previous()[0].host_str() == Some("github.com")
                && trusted_redirect(attempt.url().as_str())
            {
                attempt.follow()
            } else {
                attempt.error("untrusted update redirect")
            }
        }))
        .build()
        .map_err(network_error)
}

fn trusted_redirect(url: &str) -> bool {
    let Some(suffix) = url.strip_prefix(CDN) else {
        return false;
    };
    let id = suffix.split('?').next().unwrap_or_default();
    !url.contains('#')
        && id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn network_error(error: reqwest::Error) -> PortError {
    // GitHub 的临时下载地址包含签名参数，不能返回原始网络错误。
    PortError::Platform(
        if error.is_timeout() {
            "访问 GitHub 更新服务超时，请稍后重试。"
        } else if error.is_redirect() {
            "GitHub 更新请求被重定向到未经允许的地址。"
        } else {
            "无法连接 GitHub 更新服务，请检查网络后重试。"
        }
        .into(),
    )
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), PortError> {
    if cancel.load(Ordering::Acquire) {
        return Err(PortError::Platform("OPERATION_CANCELLED".into()));
    }
    Ok(())
}

fn request_bytes(
    request: RequestBuilder,
    sizes: RangeInclusive<u64>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<Vec<u8>, PortError> {
    check_cancel(cancel)?;
    let response = request.send();
    check_cancel(cancel)?;
    let response = response.map_err(network_error)?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            return Err(PortError::Platform(
                "GitHub 已限制访问，请稍后重试。".into(),
            ))
        }
        status => {
            return Err(PortError::Platform(format!(
                "GitHub 更新请求失败（HTTP {}）。",
                status.as_u16()
            )))
        }
    }
    if response
        .content_length()
        .is_some_and(|size| !sizes.contains(&size))
    {
        return Err(PortError::Platform(
            "GitHub 返回的文件大小不符合要求。".into(),
        ));
    }
    read_bytes(response, sizes, cancel, progress)
}

fn read_bytes(
    mut input: impl Read,
    sizes: RangeInclusive<u64>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<Vec<u8>, PortError> {
    let mut bytes = Vec::with_capacity(*sizes.start() as usize);
    let mut buffer = [0; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let count = input.read(&mut buffer);
        check_cancel(cancel)?;
        let count = count
            .map_err(|_| PortError::Platform("读取 GitHub 更新数据超时或连接中断。".into()))?;
        if count == 0 {
            break;
        }
        if (bytes.len() + count) as u64 > *sizes.end() {
            return Err(PortError::Platform("GitHub 更新数据超过大小限制。".into()));
        }
        bytes.extend_from_slice(&buffer[..count]);
        progress(bytes.len() as u64);
    }
    if !sizes.contains(&(bytes.len() as u64)) {
        return Err(PortError::Platform(
            "GitHub 更新数据不完整，请重新下载。".into(),
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;

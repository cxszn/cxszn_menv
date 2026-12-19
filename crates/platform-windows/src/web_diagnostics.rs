use crate::php_ini::local_path;
use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::{
    core::HSTRING,
    Win32::Storage::FileSystem::{
        GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    },
};

const READ_LIMIT: usize = 512 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebServerDiagnostic {
    pub server: String,
    pub detected: bool,
    pub config_paths: Vec<String>,
    pub php_references: Vec<String>,
    pub warnings: Vec<String>,
    pub checked_paths: Vec<String>,
    pub read_errors: Vec<String>,
}

pub fn diagnose_web_servers() -> Vec<WebServerDiagnostic> {
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let mut apache = vec![PathBuf::from(r"C:\Apache24\conf\httpd.conf")];
    let mut nginx = vec![PathBuf::from(r"C:\nginx\conf\nginx.conf")];
    for root in ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(|variable| std::env::var_os(variable).map(PathBuf::from))
    {
        apache.push(root.join(r"Apache24\conf\httpd.conf"));
        nginx.push(root.join(r"nginx\conf\nginx.conf"));
    }
    vec![
        diagnose(
            "IIS",
            vec![system_root.join(r"System32\inetsrv\config\applicationHost.config")],
        ),
        diagnose("Apache", apache),
        diagnose("Nginx", nginx),
    ]
}

fn diagnose(server: &str, paths: Vec<PathBuf>) -> WebServerDiagnostic {
    let mut result = WebServerDiagnostic {
        server: server.to_owned(),
        detected: false,
        config_paths: Vec::new(),
        php_references: Vec::new(),
        warnings: Vec::new(),
        checked_paths: Vec::new(),
        read_errors: Vec::new(),
    };
    let mut readable = false;
    for path in paths {
        let Ok(display) = local_path(&path) else {
            result.read_errors.push("已跳过无效的配置候选路径。".into());
            continue;
        };
        if result
            .checked_paths
            .iter()
            .any(|path| path.eq_ignore_ascii_case(&display))
        {
            continue;
        }
        let path = Path::new(&display);
        result.checked_paths.push(display.clone());
        match config_exists(path) {
            Ok(false) => continue,
            Ok(true) => result.config_paths.push(display.clone()),
            Err(error) => {
                result.read_errors.push(format!("{display}：{error}"));
                continue;
            }
        }
        let (bytes, truncated) = match read_config(path) {
            Ok(contents) => contents,
            Err(error) => {
                result.read_errors.push(format!("{display}：{error}"));
                continue;
            }
        };
        readable = true;
        let text = decode_config(&bytes);
        let mut push = |line, kind| {
            result
                .php_references
                .push(format!("{display}:{line} · {kind}"))
        };
        match server {
            "IIS" => iis_references(&text, &mut push),
            "Apache" => {
                let complete = if truncated {
                    text.rsplit_once('\n').map_or("", |(complete, _)| complete)
                } else {
                    &text
                };
                apache_references(complete, &mut push);
            }
            "Nginx" => nginx_references(&text, &mut push),
            _ => unreachable!(),
        }
        if truncated {
            result
                .warnings
                .push(format!("{display}：仅检查前 512 KiB。"));
        }
    }
    result.detected = !result.config_paths.is_empty();
    if readable && result.php_references.is_empty() {
        result
            .warnings
            .push("读取范围内未发现 PHP 或 FastCGI 引用。".into());
    }
    result
}

fn config_exists(path: &Path) -> io::Result<bool> {
    let root = path.ancestors().last().unwrap_or(path);
    if !matches!(
        unsafe { GetDriveTypeW(&HSTRING::from(root.as_os_str())) },
        2 | 3 | 6
    ) {
        return Err(io::Error::other("配置文件必须位于本地磁盘。"));
    }
    let components: Vec<_> = path.ancestors().collect();
    for component in components.into_iter().rev() {
        let metadata = match fs::symlink_metadata(component) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(io::Error::other("配置文件路径包含符号链接或重解析点。"));
        }
        if component == path && !metadata.is_file() {
            return Err(io::Error::other("配置候选路径不是常规文件。"));
        }
    }
    Ok(true)
}

fn read_config(path: &Path) -> io::Result<(Vec<u8>, bool)> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::other("配置候选路径不是常规文件。"));
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(READ_LIMIT as u64)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() == READ_LIMIT && file.metadata()?.len() > READ_LIMIT as u64;
    Ok((bytes, truncated))
}

fn decode_config(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    if let [first, second, rest @ ..] = bytes {
        let decode = match (*first, *second) {
            (0xff, 0xfe) => u16::from_le_bytes,
            (0xfe, 0xff) => u16::from_be_bytes,
            _ => {
                return String::from_utf8_lossy(
                    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
                )
            }
        };
        let words = rest.as_chunks::<2>().0.iter().copied().map(decode);
        return std::char::decode_utf16(words)
            .map(|word| word.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
            .into();
    }
    String::from_utf8_lossy(bytes)
}

fn php_pattern(value: &str) -> bool {
    value
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .any(|part| {
            [".php", ".php5", ".phtml"]
                .iter()
                .any(|extension| part.ends_with(extension))
        })
}

fn php_executable(value: &str) -> bool {
    value
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '.'))
        .any(|part| {
            matches!(part, "php-cgi" | "php-cgi.exe" | "php.exe" | "php-fpm")
                || (part.starts_with("php") && part.contains("apache") && part.ends_with(".dll"))
        })
}

fn apache_references(text: &str, push: &mut impl FnMut(usize, &'static str)) {
    let mut pending = String::new();
    let mut start = 1;
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let line = if pending.is_empty() {
            start = index + 1;
            line.trim_start()
        } else {
            line
        };
        if let Some(line) = line.strip_suffix('\\') {
            pending.push_str(line);
            continue;
        }
        pending.push_str(line);
        let lower = pending.to_ascii_lowercase();
        let (key, args) = lower
            .split_once(char::is_whitespace)
            .unwrap_or((&lower, ""));
        let argument = args
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(['"', '\'']);
        let kind = match key {
            "phpinidir" | "php_value" | "php_flag" | "php_admin_value" | "php_admin_flag" => {
                Some("PHP 配置")
            }
            "loadmodule"
                if matches!(
                    argument,
                    "php_module" | "php5_module" | "php7_module" | "php8_module"
                ) =>
            {
                Some("PHP 模块")
            }
            "loadmodule"
                if matches!(
                    argument,
                    "fcgid_module" | "fastcgi_module" | "proxy_fcgi_module"
                ) =>
            {
                Some("FastCGI 模块")
            }
            "loadfile" if php_executable(args) => Some("PHP 模块文件"),
            "fcgidwrapper"
            | "fastcgiserver"
            | "fastcgiexternalserver"
            | "fastcgiwrapper"
            | "fastcgi_config"
            | "fcgidinitialenv" => Some("FastCGI 配置"),
            "action" | "addhandler" | "sethandler" | "addtype" | "proxypass" | "proxypassmatch"
            | "scriptalias" | "scriptaliasmatch" => {
                if args.contains("fcgi://") || matches!(argument, "fcgid-script" | "fastcgi-script")
                {
                    Some("FastCGI 处理程序")
                } else if php_pattern(args)
                    || php_executable(args)
                    || args.contains("application/x-httpd-php")
                {
                    Some("PHP 处理程序")
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(kind) = kind.filter(|_| !args.trim().is_empty()) {
            push(start, kind);
        }
        pending.clear();
    }
}

// shortcut: direct directives only, use a server config parser if effective includes are needed.
fn nginx_references(text: &str, push: &mut impl FnMut(usize, &'static str)) {
    let mut directive = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut comment = false;
    let mut variable = false;
    let mut line = 1;
    let mut start = 1;
    for c in text.chars() {
        if c == '\n' {
            line += 1;
            comment = false;
        }
        if comment || directive.is_empty() && c.is_whitespace() {
            continue;
        }
        if directive.is_empty() {
            start = line;
        }
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if let Some(end) = quote {
            if c == end {
                quote = None;
            }
        } else if variable {
            variable = c != '}';
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                '{' if directive.ends_with('$') => variable = true,
                '#' => {
                    comment = true;
                    continue;
                }
                ';' | '{' | '}' => {
                    let (key, args) = directive
                        .split_once(char::is_whitespace)
                        .unwrap_or((&directive, ""));
                    let kind = match (key, c) {
                        ("fastcgi_pass", ';') => Some("FastCGI 上游"),
                        ("fastcgi_param", ';') => Some("FastCGI 参数"),
                        ("fastcgi_index" | "fastcgi_split_path_info", ';') => {
                            Some("FastCGI 路径配置")
                        }
                        ("include", ';')
                            if matches!(
                                args.trim()
                                    .trim_matches(['\'', '"'])
                                    .rsplit(['/', '\\'])
                                    .next(),
                                Some("fastcgi_params" | "fastcgi.conf")
                            ) =>
                        {
                            Some("FastCGI 配置引用")
                        }
                        ("location", '{') if php_pattern(&args.to_ascii_lowercase()) => {
                            Some("PHP 路由规则")
                        }
                        _ => None,
                    };
                    if let Some(kind) = kind.filter(|_| !args.trim().is_empty()) {
                        push(start, kind);
                    }
                    directive.clear();
                    continue;
                }
                _ => {}
            }
        }
        directive.push(c);
    }
}

fn iis_references(mut text: &str, push: &mut impl FnMut(usize, &'static str)) {
    let mut line = 1;
    let mut fastcgi = false;
    let mut handlers = false;
    while let Some(start) = text.find('<') {
        line += text[..start].bytes().filter(|&b| b == b'\n').count();
        let element = &text[start..];
        let skipped = element
            .strip_prefix("<!--")
            .map(|body| (body, "-->"))
            .or_else(|| element.strip_prefix("<![CDATA[").map(|body| (body, "]]>")));
        let end = if let Some((body, marker)) = skipped {
            let Some(end) = body.find(marker) else { break };
            element.len() - body.len() + end + marker.len()
        } else {
            let mut quote = None;
            let Some(end) = element.find(|c| match quote {
                Some(end) if c == end => {
                    quote = None;
                    false
                }
                Some(_) => false,
                None if matches!(c, '\'' | '"') => {
                    quote = Some(c);
                    false
                }
                None => c == '>',
            }) else {
                break;
            };
            let tag = element[1..end].trim_end();
            match tag.split_whitespace().next() {
                Some("fastCgi") => fastcgi = !tag.ends_with('/'),
                Some("/fastCgi") => fastcgi = false,
                Some("handlers") => handlers = !tag.ends_with('/'),
                Some("/handlers") => handlers = false,
                _ => {
                    if let Some(kind) = iis_element(tag, fastcgi, handlers) {
                        push(line, kind);
                    }
                }
            }
            end + 1
        };
        line += element[..end].bytes().filter(|&b| b == b'\n').count();
        text = &element[end..];
    }
}

fn iis_element(element: &str, fastcgi: bool, handlers: bool) -> Option<&'static str> {
    let (tag, mut attributes) = element.split_once(char::is_whitespace)?;
    if !matches!(tag, "application" | "add") {
        return None;
    }
    while let Some((key, value)) = attributes.split_once('=') {
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        let (value, rest) = value[1..].split_once(quote)?;
        let value = value.to_ascii_lowercase();
        match (tag, key.trim()) {
            ("application", "fullPath") if php_executable(&value) => {
                return Some("PHP FastCGI 应用程序")
            }
            ("application", "fullPath") if fastcgi && !value.is_empty() => {
                return Some("FastCGI 应用程序")
            }
            ("add", "scriptProcessor") if php_executable(&value) => return Some("PHP 处理程序"),
            ("add", "modules")
                if value
                    .split(',')
                    .any(|module| module.trim() == "fastcgimodule") =>
            {
                return Some("FastCGI 处理程序")
            }
            ("add", "path") if handlers && php_pattern(&value) => return Some("PHP 处理程序"),
            _ => {}
        }
        attributes = rest;
    }
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        fs::{self, OpenOptions},
        os::windows::fs::OpenOptionsExt,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Configs(PathBuf);

    impl Configs {
        fn new() -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root =
                std::env::temp_dir().join(format!("menv-web-{}-{stamp}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn write(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, content).unwrap();
            path
        }
    }

    impl Drop for Configs {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn missing_and_unreadable_files_do_not_hide_readable_configurations() {
        let configs = Configs::new();
        let locked = configs.write("locked.conf", "");
        let file_lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked)
            .unwrap();
        let readable = configs.write("httpd.conf", "PHPIniDir \"C:/private/php\"\n");
        let missing = configs.0.join("missing.conf");
        let directory = configs.0.join("directory.conf");
        fs::create_dir(&directory).unwrap();
        let report = diagnose("Apache", vec![locked.clone(), missing, directory, readable]);
        drop(file_lock);
        assert!(report.detected);
        assert_eq!(report.checked_paths.len(), 4);
        assert_eq!(report.config_paths.len(), 2);
        assert_eq!(report.read_errors.len(), 2);
        assert!(report.read_errors[0].contains("locked.conf"));
        assert!(report.read_errors[1].contains("directory.conf"));
        assert_eq!(report.php_references.len(), 1);
        assert!(report.php_references[0].contains("httpd.conf:1"));
    }

    #[test]
    fn bounds_reads_and_reports_truncation() {
        let configs = Configs::new();
        let mut body = b"fastcgi_pass 127.0.0.1:9000;\n".to_vec();
        body.resize(READ_LIMIT - 8, b' ');
        body.extend_from_slice(b"fastcgi_pass backend;\n");
        let path = configs.write("large.conf", body);
        let report = diagnose("Nginx", vec![path]);
        assert_eq!(report.php_references.len(), 1);
        assert_eq!(report.warnings.len(), 1);
        assert!(report.warnings[0].contains("large.conf"));
        assert!(report.warnings[0].contains("512 KiB"));
    }

    #[test]
    fn nginx_reports_inline_and_multiline_directives_without_their_values() {
        let configs = Configs::new();
        let path = configs.write(
            "nginx.conf",
            r#"# fastcgi_pass comment-secret;
http { server { location ~ \.php$ { fastcgi_pass $secret_backend;
    fastcgi_param TOKEN "private=secret; # fastcgi_pass should-not-match";
    fastcgi_pass
      ${private_backend};
    set $foo fastcgi_pass;
    include fastcgi_params;
    include not-fastcgi_params.conf;
} } }
"#,
        );
        let report = diagnose("Nginx", vec![path]);
        assert_eq!(report.php_references.len(), 5);
        assert_eq!(
            report
                .php_references
                .iter()
                .filter(|reference| reference.contains("nginx.conf:2"))
                .count(),
            2
        );
        assert!(report
            .php_references
            .iter()
            .any(|reference| reference.contains("nginx.conf:4")));
        let output = serde_json::to_string(&report).unwrap();
        for secret in ["secret", "private_backend", "TOKEN", "$foo"] {
            assert!(!output.contains(secret));
        }
    }

    #[test]
    fn apache_reports_php_cgi_and_handlers_without_leaking_paths_or_arguments() {
        let configs = Configs::new();
        let path = configs.write(
            "httpd.conf",
            r#"# LoadModule php_module "C:/secret/php8apache2_4.dll"
SetEnv UNRELATED php
LoadModule PHP_MODULE "C:/secret/php8apache2_4.dll"
Action application/x-httpd-php /php/php-cgi.exe
SetHandler "proxy:fcgi://user:secret@backend"
ProxyPassMatch "^/(.*\.php)$" \
  "fcgi://another-secret/path"
FcgidInitialEnv PHP_FCGI_MAX_REQUESTS secret-number
"#,
        );
        let report = diagnose("Apache", vec![path]);
        assert_eq!(report.php_references.len(), 5);
        assert!(report
            .php_references
            .iter()
            .any(|reference| reference.contains("httpd.conf:6")));
        let output = serde_json::to_string(&report).unwrap();
        for secret in ["secret", "user:", "PHP_FCGI_MAX_REQUESTS"] {
            assert!(!output.contains(secret));
        }
    }

    #[test]
    fn iis_reports_active_multiline_xml_elements_and_skips_comments_and_cdata() {
        let configs = Configs::new();
        let xml = r#"<configuration>
  <!-- <add name="PHP" path="*.php" modules="FastCgiModule" /> -->
  <system.webServer><fastCgi>
    <application fullPath="C:\secret\php-cgi.exe" arguments="-d secret='a>b'" />
    <application fullPath="C:\secret\python.exe" />
  </fastCgi><handlers>
    <add name="my-secret" path="*.php"
      modules="FastCgiModule" scriptProcessor="C:\secret\php-cgi.exe" />
    <add name="php is a label" path="*.txt" />
    <![CDATA[<add name="PHP" path="*.php" />]]>
  </handlers></system.webServer>
  <other><add path="homepage.php" /></other>
</configuration>
"#;
        let bytes: Vec<_> = std::iter::once(0xfeff)
            .chain(xml.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        let path = configs.write("applicationHost.config", bytes);
        let report = diagnose("IIS", vec![path]);
        assert_eq!(report.php_references.len(), 3);
        assert!(report.php_references[0].contains("applicationHost.config:4"));
        assert!(report.php_references[1].contains("applicationHost.config:5"));
        assert!(report.php_references[2].contains("applicationHost.config:7"));
        assert!(!serde_json::to_string(&report).unwrap().contains("secret"));
    }

    #[test]
    fn distinguishes_missing_only_from_blocked_candidate() {
        let configs = Configs::new();
        let missing = diagnose("Nginx", vec![configs.0.join("missing.conf")]);
        assert!(!missing.detected);
        assert_eq!(missing.checked_paths.len(), 1);
        assert!(missing.read_errors.is_empty());
        assert!(missing.warnings.is_empty());

        let blocked = diagnose(
            "Nginx",
            vec![PathBuf::from(r"\\not-contacted\secret-share\nginx.conf")],
        );
        assert!(!blocked.detected);
        assert!(blocked.checked_paths.is_empty());
        assert_eq!(blocked.read_errors.len(), 1);
        assert!(!serde_json::to_string(&blocked)
            .unwrap()
            .contains("secret-share"));
    }
}

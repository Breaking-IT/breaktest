//! Checks on a request and its scripts.

use super::*;

impl Checker<'_> {
    pub(super) fn script(&mut self, file: usize, here: &[String], script: &ScriptRef) {
        self.has_script = true;
        match (&script.file, &script.inline) {
            (Some(_), Some(_)) => self.error(
                file,
                here,
                "script-source",
                "give `file` or `inline`, not both",
            ),
            (None, None) => self.error(
                file,
                here,
                "script-source",
                "a script needs `file` or `inline`",
            ),
            (Some(path), None) => {
                self.file_exists(file, &at(here, &["file"]), path, "script file");
            }
            (None, Some(code)) => {
                if code.trim().is_empty() {
                    self.warning(
                        file,
                        &at(here, &["inline"]),
                        "empty-script",
                        "the script is empty",
                    );
                }
            }
        }
    }

    pub(super) fn request(&mut self, file: usize, here: &[String], r: &Request) {
        let plan = self.plan;
        for (host, address) in &r.hosts {
            if address.parse::<std::net::IpAddr>().is_err() {
                self.error(
                    file,
                    &at(here, &["hosts", host]),
                    "address",
                    "hosts must map names to IP addresses",
                );
            }
        }
        if let Some(rules) = &r.auth {
            for (i, a) in rules.iter().enumerate() {
                let entry = at(here, &["auth", &i.to_string()]);
                for (key, value) in [
                    ("url", &a.url),
                    ("username", &a.username),
                    ("password", &a.password),
                ] {
                    self.text(file, &at(&entry, &[key]), value);
                }
                if !a.url.is_empty()
                    && !a.url.contains("${")
                    && !(a.url.starts_with("http://") || a.url.starts_with("https://"))
                {
                    self.error(file, &entry, "auth", "auth.url must be an HTTP URL prefix");
                }
            }
        }
        if let Some(address) = &r.source_address {
            if address.parse::<std::net::IpAddr>().is_err() {
                self.error(
                    file,
                    &at(here, &["sourceAddress"]),
                    "address",
                    "sourceAddress must be a local IP address",
                );
            }
        }
        if let Some(proxy) = &r.proxy {
            if !proxy.url.starts_with("http://")
                || proxy.url.contains("${")
                || proxy.username.as_deref().is_some_and(|v| v.contains("${"))
                || proxy.password.as_deref().is_some_and(|v| v.contains("${"))
            {
                self.error(
                    file,
                    &at(here, &["proxy"]),
                    "proxy",
                    "proxy.url must be a literal http:// proxy address",
                );
            }
        }
        match (&r.url, &r.path) {
            (None, None) => self.error(
                file,
                here,
                "request-target",
                "a request needs `url` or `path`",
            ),
            (Some(_), Some(_)) => self.error(
                file,
                &at(here, &["path"]),
                "request-target",
                "give `url` or `path`, not both",
            ),
            (Some(url), None) => {
                self.text(file, &at(here, &["url"]), url);
                if !url.contains("${")
                    && !url.starts_with("http://")
                    && !url.starts_with("https://")
                {
                    self.error(file, &at(here, &["url"]), "request-target", format!("`{url}` is not a full URL; it must start with http:// or https://, or use `path`"));
                }
            }
            (None, Some(path)) => {
                self.text(file, &at(here, &["path"]), path);
                if let Some(why) = self.no_base_url.clone() {
                    self.error(file, &at(here, &["path"]), "no-base-url", why);
                } else if !path.starts_with('/') && !path.starts_with("${") {
                    self.warning(
                        file,
                        &at(here, &["path"]),
                        "request-target",
                        format!("`{path}` does not start with `/`"),
                    );
                }
            }
        }
        if let Some(name) = &r.name {
            self.text(file, &at(here, &["name"]), name);
        }
        if let Some(id) = &r.id
            && (id.is_empty()
                || id.len() > 32
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        {
            self.error(
                file,
                &at(here, &["id"]),
                "id",
                format!(
                    "`{id}` is not a request id; it has letters, digits, `-` and `_`, at most 32"
                ),
            );
        }
        if let Some(id) = &r.id {
            let place = format!(
                "{}: {}",
                self.loaded.files[file]
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                here.join(".")
            );
            if let Some(first) = self.ids.get(id) {
                let message =
                    format!("request id `{id}` is also used at {first}; an id names one request");
                self.warning(file, &at(here, &["id"]), "duplicate-id", message);
            } else {
                self.ids.insert(id.clone(), place);
            }
        }
        if let Some(label) = &r.encoding {
            if encoding_rs::Encoding::for_label(label.as_bytes()).is_none() {
                self.error(file, &at(here, &["encoding"]), "encoding", format!("`{label}` is not a known character set; write for example UTF-8, ISO-8859-1 or windows-1252"));
            }
        }
        if let Some(method) = &r.method
            && (method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()))
        {
            self.error(
                file,
                &at(here, &["method"]),
                "method",
                format!(
                    "`{method}` is not an HTTP method; write it in capitals, for example {}",
                    method.to_ascii_uppercase()
                ),
            );
        }
        for (name, value) in &r.query {
            self.scalar(file, &at(here, &["query", name]), value);
        }
        for (name, value) in &r.headers {
            self.text(file, &at(here, &["headers", name]), value);
        }
        for (i, name) in r.use_headers.iter().enumerate() {
            if !plan.shared.headers.contains_key(name) {
                let known = plan
                    .shared
                    .headers
                    .keys()
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let hint = if known.is_empty() {
                    "no `shared.headers` are defined".to_owned()
                } else {
                    format!("defined: {known}")
                };
                self.error(
                    file,
                    &at(here, &["useHeaders", &i.to_string()]),
                    "unknown-header-profile",
                    format!("header set `{name}` does not exist; {hint}"),
                );
            }
        }
        match &r.body {
            Some(Body::Text(text)) => self.text(file, &at(here, &["body"]), text),
            Some(Body::Structured(StructuredBody::Json(value))) => {
                self.json(file, &at(here, &["body", "json"]), value)
            }
            Some(Body::Structured(StructuredBody::Form(fields))) => {
                for (name, value) in fields {
                    self.scalar(file, &at(here, &["body", "form", name]), value);
                }
            }
            Some(Body::Structured(StructuredBody::File(path))) => {
                self.file_exists(file, &at(here, &["body", "file"]), path, "body file");
            }
            Some(Body::Structured(StructuredBody::Multipart(multipart))) => {
                let base = at(here, &["body", "multipart"]);
                if multipart.fields.is_empty() && multipart.files.is_empty() {
                    self.error(
                        file,
                        &base,
                        "empty-body",
                        "a multipart body needs `fields`, `files` or both",
                    );
                }
                for (name, value) in &multipart.fields {
                    self.scalar(file, &at(&base, &["fields", name]), value);
                }
                for (index, upload) in multipart.files.iter().enumerate() {
                    let part = at(&base, &["files", &index.to_string()]);
                    if upload.name.trim().is_empty() {
                        self.error(
                            file,
                            &at(&part, &["name"]),
                            "empty-name",
                            "an upload needs the name of its form field",
                        );
                    }
                    self.file_exists(file, &at(&part, &["file"]), &upload.file, "upload file");
                    if let Some(filename) = &upload.filename {
                        self.text(file, &at(&part, &["filename"]), filename);
                    }
                }
            }
            None => {}
        }
        for (key, hooks) in [("before", &r.before), ("after", &r.after)] {
            for (i, hook) in hooks.iter().enumerate() {
                self.script(
                    file,
                    &at(here, &[key, &i.to_string(), "script"]),
                    &hook.script,
                );
            }
        }
        for (name, extract) in &r.extract {
            self.extract(file, &at(here, &["extract", name]), name, extract);
        }
        for (i, assert) in r.assert.iter().enumerate() {
            self.assert(file, &at(here, &["assert", &i.to_string()]), assert);
        }
    }
}

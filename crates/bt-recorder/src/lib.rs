//! The recording proxy: an HTTP and HTTPS proxy with its own certificate authority that
//! records what passes through it as a HAR. Converting the HAR into a project is
//! `bt_import::har_project`.

pub mod proxy;

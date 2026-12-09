//! Seedpipe's embedded entry point for Android.

#[cfg(all(target_os = "android", feature = "persist"))]
mod android;
pub mod awake;
#[cfg(all(any(target_os = "android", test), feature = "persist"))]
mod embedded;
pub mod host;
#[cfg(any(all(target_os = "android", feature = "persist"), test))]
mod logcat;

#[cfg(all(test, feature = "persist"))]
mod tests {
    #![allow(clippy::expect_used)]

    use super::embedded::Server;

    #[test]
    fn embedded_network_settings_report_no_https_on_first_start() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let server = Server::start(directory.path(), "test-token", 0, true, None).expect("server");
        let url = format!("http://127.0.0.1:{}/api/v1/network-access", server.port());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(async {
                let response = seedpipe_engine::http_client()
                    .build()
                    .expect("client")
                    .get(url)
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .expect("response");
                assert_eq!(response.status(), reqwest::StatusCode::OK);
                let state: serde_json::Value = response.json().await.expect("settings JSON");
                assert_eq!(state["enabled"], false);
                assert!(state["https_url"].is_null());
            });
        server.stop();
    }

    #[test]
    fn embedded_server_keeps_management_token_private() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let server = Server::start(directory.path(), "test-token", 0, true, None)
            .expect("start embedded server");
        let endpoint = format!("http://127.0.0.1:{}/api/v1/torrents", server.port());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("client runtime")
            .block_on(async {
                let client = seedpipe_engine::http_client().build().expect("HTTP client");
                let response = client
                    .get(&endpoint)
                    .send()
                    .await
                    .expect("unauthenticated request");
                assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
                let response = client
                    .get(&endpoint)
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .expect("authenticated request");
                assert_eq!(response.status(), reqwest::StatusCode::OK);
                assert_eq!(response.text().await.expect("response"), "[]");
            });
        server.stop();
    }
    #[cfg(feature = "web-ui")]
    #[test]
    fn embedded_web_console_requires_sign_in() {
        let directory = tempfile::tempdir().expect("temporary state directory");
        let server = Server::start(directory.path(), "test-token", 0, true, None)
            .expect("start embedded server");
        let origin = format!("http://127.0.0.1:{}", server.port());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("client runtime")
            .block_on(async {
                let client = seedpipe_engine::http_client()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .expect("test client");
                let sign_in = client
                    .get(format!("{origin}/ui"))
                    .send()
                    .await
                    .expect("sign in page");
                assert!(
                    sign_in
                        .text()
                        .await
                        .expect("page text")
                        .contains("Management token")
                );
                let events = client
                    .get(format!("{origin}/ui/settings"))
                    .send()
                    .await
                    .expect("protected page");
                // Signed out, a page goes to sign-in rather than a bare 401.
                assert_eq!(events.status(), reqwest::StatusCode::SEE_OTHER);
                assert_eq!(events.headers()["location"], "/ui");
                let session = client
                    .post(format!("{origin}/ui/session"))
                    .header("Origin", &origin)
                    .form(&[("token", "test-token")])
                    .send()
                    .await
                    .expect("create session");
                assert_eq!(session.status(), reqwest::StatusCode::SEE_OTHER);
                let cookie = session.headers()["set-cookie"]
                    .to_str()
                    .expect("session cookie")
                    .split(';')
                    .next()
                    .expect("cookie value");
                let page = client
                    .get(format!("{origin}/ui"))
                    .header("Cookie", cookie)
                    .send()
                    .await
                    .expect("library page");
                assert!(
                    page.text()
                        .await
                        .expect("page text")
                        .contains(r#"id="library-heading""#)
                );
            });
        server.stop();
    }
}

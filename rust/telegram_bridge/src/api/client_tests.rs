use std::net::{SocketAddrV4, SocketAddrV6, TcpListener};
use std::sync::Arc;
use std::time::Duration;

use grammers_session::types::DcOption;
use telegram_core::client::{Config, Failure, FailureKind};
use telegram_core::connection::Limits;
use telegram_core::Env;

use super::super::runtime::guard;
use super::super::types::FailureKindDto;
use super::BridgeClient;

/// A client whose datacenter accepts the connection and never answers.
fn silent() -> (Arc<BridgeClient>, TcpListener) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a port");
    let ipv4 = SocketAddrV4::new(
        [127, 0, 0, 1].into(),
        server.local_addr().expect("an address").port(),
    );
    let client = BridgeClient::with(Config {
        env: Env::Test,
        api_id: 1,
        api_hash: "hash".to_owned(),
        // Longer than the test: only the close may end the call.
        limits: Limits {
            request: Duration::from_secs(60),
            total: Duration::from_secs(60),
            close: Duration::from_secs(1),
        },
        dcs: vec![DcOption {
            id: 2,
            ipv4,
            ipv6: SocketAddrV6::new(ipv4.ip().to_ipv6_mapped(), ipv4.port(), 0, 0),
            auth_key: None,
        }],
    });
    (Arc::new(client), server)
}

/// Waits for `work`, but not for ever.
async fn soon<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), work)
        .await
        .expect("it ends")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_fails_its_own_call_as_network() {
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let other = tokio::spawn(guard(async {
        let _ = wait.await;
        Ok(1)
    }));
    let failed: Result<i32, Failure> = soon(guard(async { panic!("inside a call") })).await;
    assert_eq!(failed, Err(Failure::of(FailureKind::Network)));
    let _ = release.send(());
    assert_eq!(soon(other).await.expect("the other call"), Ok(1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_ends_a_waiting_call_and_may_be_called_twice() {
    let (client, server) = silent();
    server.set_nonblocking(true).expect("a socket");
    let waiting = tokio::spawn({
        let client = Arc::clone(&client);
        async move {
            client
                .sign_in_bot(format!("1:{}", "a".repeat(35)))
                .await
                .map(drop)
        }
    });
    // The call is on the wire once the server sees it.
    let _socket = soon(async {
        loop {
            match server.accept() {
                Ok((socket, _)) => return socket,
                Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
    })
    .await;
    assert!(!waiting.is_finished());

    soon(client.close()).await.ok().expect("closed");
    let ended = soon(waiting).await.expect("the call");
    assert!(matches!(ended, Err(e) if e.kind == FailureKindDto::Closed));

    soon(client.close()).await.ok().expect("closed again");
    let after = soon(client.me()).await;
    assert!(matches!(after, Err(e) if e.kind == FailureKindDto::Closed
        || e.kind == FailureKindDto::LoginRequired));
}

//! The existing owned global over TCP, with independent owner, worker,
//! physical service and byte-inbox processes. No file, queue descriptor,
//! shared Rust memory or EndpointBinding crosses a process boundary. This is
//! a loopback network-inbox fixture, not arbitrary transport qualification.
use super::{Global, Loan, Queued, Read, Value, g};
use crate::runtime::{SessionKitStorage, ids::SessionId};
use std::{net::SocketAddr, process::Command, string::ToString, time::Duration, vec};

#[path = "../../../../../tests/support/network_inbox.rs"]
mod inbox;
use inbox::{Broker, NetworkTransport, Process};

mod composed;
mod failure;
mod open_choice;
mod peers;
use super::preemption_program;
mod preemption;

const SID: SessionId = SessionId::new(9020);
const WORKER: &str = "g::role_projection::tests::native::network::worker_process";
const SERVICE: &str = "g::role_projection::tests::native::network::service_process";
const BROKER: &str = "g::role_projection::tests::native::network::broker_process";

#[hibana_runtime::main]
#[test]
async fn tcp_handoff_preserves_an_unread_frame_after_the_sender_process_exits()
-> core::result::Result<(), hibana::EndpointError> {
    let owner_program = crate::runtime::program::project::<0>(&g::Program::<Global>::new());
    let db_program = crate::runtime::program::project::<10>(&g::Program::<Global>::new());
    let broker = Broker::start(BROKER).await;
    let mut service_process = Process::spawn(
        Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", SERVICE, "--nocapture"])
            .env("HIBANA_NETWORK_ADDRESS", broker.address.to_string())
            .env("HIBANA_NETWORK_PARENT", std::process::id().to_string()),
    )
    .unwrap();
    let mut worker_process = Process::spawn(
        Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", WORKER, "--nocapture"])
            .env("HIBANA_NETWORK_ADDRESS", broker.address.to_string())
            .env("HIBANA_NETWORK_PARENT", std::process::id().to_string()),
    )
    .unwrap();
    {
        let mut slab = vec![0; 64 * 1024];
        let mut storage = SessionKitStorage::uninit();
        let rv = storage
            .init()
            .rendezvous(
                &mut slab,
                NetworkTransport::new([broker.address; 256], None),
            )
            .unwrap();
        assert!(rv.enter(SID, &db_program).is_err());
        let mut owner = rv.enter(SID, &owner_program).unwrap();
        let db = owner.recv::<Loan>().await.unwrap();
        owner.send::<Loan>(db).await.unwrap();

        // Test scheduling only: the returning process must be gone and the
        // ordinary frame must remain unread in the actual TCP inbox before
        // this receiver commits the return. Observations confer no authority.
        assert!((worker_process).wait().await.unwrap().success());
        hibana_runtime::race(
            async {
                let _: () = (async {
                    loop {
                        let journal = broker.journal().await;
                        let queued = journal.iter().find(|(operation, packet)| {
                            *operation == 1
                                && packet[6] == 10
                                && packet[9..] == 123u32.to_be_bytes()
                        });
                        if let Some((_, queued)) = queued {
                            assert!(
                                !journal
                                    .iter()
                                    .any(|(operation, packet)| *operation == 2 && packet == queued)
                            );
                            break;
                        }
                        hibana_runtime::host::sleep(Duration::from_millis(1))
                            .await
                            .unwrap();
                    }
                })
                .await;
                Ok::<_, std::io::Error>(())
            },
            hibana_runtime::host::deadline(Duration::from_secs(5)),
        )
        .await
        .unwrap();

        let mut db = owner.recv::<Loan>().await.unwrap();
        assert_eq!(db.recv::<Queued>().await.unwrap(), 123);
        db.send::<Read>(&1).await.unwrap();
        assert_eq!(db.recv::<Value>().await.unwrap(), 45);
        owner.send::<Loan>(db).await.unwrap();
    }
    assert!((service_process).wait().await.unwrap().success());
    let journal = broker.journal().await;
    let accepted: std::vec::Vec<_> = journal
        .iter()
        .filter(|(operation, _)| *operation == 1)
        .map(|(_, packet)| packet)
        .collect();
    let received: std::vec::Vec<_> = journal
        .iter()
        .filter(|(operation, _)| *operation == 2)
        .map(|(_, packet)| packet)
        .collect();
    assert_eq!(
        accepted.len(),
        9,
        "every ordinary and owned frame is recorded"
    );
    assert_eq!(
        received.len(),
        accepted.len(),
        "no accepted frame remains unread"
    );
    for packet in accepted {
        assert_eq!(
            received
                .iter()
                .filter(|candidate| **candidate == packet)
                .count(),
            1
        );
    }
    drop(worker_process);
    drop(service_process);
    drop(broker);

    Ok(())
}

#[hibana_runtime::main]
#[test]
#[ignore = "separate initial issuer and physical service for the network fixture"]
async fn service_process() -> core::result::Result<(), hibana::EndpointError> {
    let parent: u32 = std::env::var("HIBANA_NETWORK_PARENT")
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(parent, std::process::id());
    let address: SocketAddr = std::env::var("HIBANA_NETWORK_ADDRESS")
        .unwrap()
        .parse()
        .unwrap();
    let service_program = crate::runtime::program::project::<2>(&g::Program::<Global>::new());
    let db_program = crate::runtime::program::project::<10>(&g::Program::<Global>::new());
    let mut value = 41u32;
    // SAFETY: this process exclusively owns value and its initial issuer.
    // The final return is received and dropped before the binding ends.
    let binding = unsafe { crate::runtime::transport::EndpointBinding::new() };
    let mut slab = vec![0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            NetworkTransport::new([address; 256], Some((10, &binding))),
        )
        .unwrap();
    let mut service = rv.enter(SID, &service_program).unwrap();
    let db = rv.enter(SID, &db_program).unwrap();
    service.send::<Loan>(db).await.unwrap();
    value += service.recv::<Read>().await.unwrap();
    service.send::<Value>(&value).await.unwrap();
    service.send::<Queued>(&123).await.unwrap();
    value += service.recv::<Read>().await.unwrap();
    service.send::<Value>(&value).await.unwrap();
    drop(service.recv::<Loan>().await.unwrap());
    assert_eq!(value, 45);

    Ok(())
}

#[hibana_runtime::main]
#[test]
#[ignore = "separate process entrypoint exercised by the network parent fixture"]
async fn worker_process() -> core::result::Result<(), hibana::EndpointError> {
    let parent: u32 = std::env::var("HIBANA_NETWORK_PARENT")
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(parent, std::process::id());
    let address: SocketAddr = std::env::var("HIBANA_NETWORK_ADDRESS")
        .unwrap()
        .parse()
        .unwrap();
    let worker_program = crate::runtime::program::project::<1>(&g::Program::<Global>::new());
    let db_program = crate::runtime::program::project::<10>(&g::Program::<Global>::new());
    let mut slab = vec![0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, NetworkTransport::new([address; 256], None))
        .unwrap();
    assert!(rv.enter(SID, &db_program).is_err());
    let mut worker = rv.enter(SID, &worker_program).unwrap();
    let mut db = worker.recv::<Loan>().await.unwrap();
    db.send::<Read>(&3).await.unwrap();
    assert_eq!(db.recv::<Value>().await.unwrap(), 44);
    worker.send::<Loan>(db).await.unwrap();

    Ok(())
}

#[hibana_runtime::main]
#[test]
#[ignore = "separate byte-inbox server exercised by the network parent fixture"]
async fn broker_process() -> core::result::Result<(), hibana::EndpointError> {
    assert_eq!(std::env::var("HIBANA_NETWORK_BROKER").unwrap(), "1");
    inbox::serve(|_| Duration::ZERO).await;

    Ok(())
}

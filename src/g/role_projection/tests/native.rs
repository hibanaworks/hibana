//! Real processes share only kernel datagram queues, never runtime memory.
//! Each role uses the normal public projection entry point. The type aliases
//! retain this fixture's single global; no private role image bypass is used.
use super::{Loan, Read, Value};
use crate::{
    g,
    runtime::{SessionKitStorage, ids::SessionId},
};
use std::{
    fs::OpenOptions,
    io::{Read as _, Seek, SeekFrom, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{net::UnixDatagram, process::CommandExt},
    },
    process::{Child, Command, Stdio},
    string::{String, ToString},
    time::Duration,
    vec,
    vec::Vec,
};

#[path = "../../../../tests/support/native_mailbox.rs"]
mod mailbox;
use mailbox::{Mailboxes, NativeTransport};

mod composed;
mod failure;
mod network;
mod preemption;
#[path = "native/preemption/program.rs"]
mod preemption_program;
mod retirement;

type Queued = g::Msg<5, u32>;

// SERVICE grants DB to OWNER, which lends it to WORKER. After the return,
// OWNER continues DB's protocol and returns the finished right to SERVICE.
type Global = g::Seq<
    g::Send<2, 0, Loan>,
    g::Seq<
        g::Send<0, 1, Loan>,
        g::Seq<
            g::Send<10, 2, Read>,
            g::Seq<
                g::Send<2, 10, Value>,
                g::Seq<
                    g::Send<1, 0, Loan>,
                    g::Seq<
                        g::Send<2, 10, Queued>,
                        g::Seq<
                            g::Send<10, 2, Read>,
                            g::Seq<g::Send<2, 10, Value>, g::Send<0, 2, Loan>>,
                        >,
                    >,
                >,
            >,
        >,
    >,
>;

// At most one lane per source event; provision this derived upper bound.
const LANES: usize = g::ProgramProjection::<Global, 16>::SOURCE_EFF_LIST.len();
const SID: SessionId = SessionId::new(9010);
const WORKER: &str = "g::role_projection::tests::native::worker_process";

struct ChildGuard(Option<Child>);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            child.wait().expect("reap native proof child");
        }
    }
}

#[hibana_runtime::main]
#[test]
async fn a_process_returns_the_endpoint_and_exits_before_its_continuation_runs()
-> std::io::Result<()> {
    let owner_program = crate::runtime::program::project::<0>(&g::Program::<Global>::new());
    let service_program = crate::runtime::program::project::<2>(&g::Program::<Global>::new());
    let db_program = crate::runtime::program::project::<10>(&g::Program::<Global>::new());
    let mailboxes = Mailboxes::new(&[0, 1, 2, 10], LANES).unwrap();
    let resource_path = mailboxes.directory().join("resource");
    let mut resource = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&resource_path)
        .unwrap();
    std::fs::remove_file(resource_path).unwrap();
    resource.write_all(&41u32.to_be_bytes()).unwrap();
    // SAFETY: this unlinked file has one service owner and no other resource
    // handles. The binding lives until the child is reaped and all runtimes
    // and inherited queues have been fenced by destruction of the namespace.
    let binding = unsafe { crate::runtime::transport::EndpointBinding::new() };

    let inherited = mailboxes.descriptors(&[1, 10]).unwrap();
    let descriptors = inherited
        .iter()
        .map(|((role, lane), socket)| std::format!("{role},{lane},{}", socket.as_raw_fd()))
        .collect::<Vec<_>>()
        .join(";");
    let raw_descriptors: Vec<_> = inherited
        .iter()
        .map(|(_, socket)| socket.as_raw_fd())
        .collect();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--ignored", "--exact", WORKER, "--nocapture"])
        .env("HIBANA_NATIVE_DIRECTORY", mailboxes.directory())
        .env("HIBANA_NATIVE_DESCRIPTORS", descriptors)
        .env("HIBANA_NATIVE_PARENT", std::process::id().to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: the post-fork callback only performs async-signal-safe fcntl
    // calls on these owned, distinct descriptors. No allocation or lock is
    // used. All other descriptors keep their standard close-on-exec flag.
    unsafe {
        command.pre_exec(move || {
            for &fd in &raw_descriptors {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = ChildGuard(Some(command.spawn().unwrap()));
    drop(inherited);

    {
        let owner_io = NativeTransport::new(
            mailboxes.directory(),
            mailboxes.descriptors(&[0, 10]).unwrap(),
            None,
        )
        .unwrap();
        let service_io = NativeTransport::new(
            mailboxes.directory(),
            mailboxes.descriptors(&[2, 10]).unwrap(),
            Some((10, &binding)),
        )
        .unwrap();
        let mut owner_slab = vec![0; 64 * 1024];
        let mut service_slab = vec![0; 64 * 1024];
        let mut owner_storage = SessionKitStorage::uninit();
        let mut service_storage = SessionKitStorage::uninit();
        let owner_rv = owner_storage
            .init()
            .rendezvous(&mut owner_slab, owner_io)
            .unwrap();
        let service_rv = service_storage
            .init()
            .rendezvous(&mut service_slab, service_io)
            .unwrap();
        assert!(
            owner_rv.enter(SID, &db_program).is_err(),
            "OS handles are not an initial resource authority"
        );
        let mut owner = owner_rv.enter(SID, &owner_program).unwrap();
        let mut service = service_rv.enter(SID, &service_program).unwrap();
        let db = service_rv.enter(SID, &db_program).unwrap();
        async {
            async {
                service.send::<Loan>(db).await.unwrap();
                let delta = service.recv::<Read>().await.unwrap();
                let mut bytes = [0; 4];
                resource.seek(SeekFrom::Start(0)).unwrap();
                resource.read_exact(&mut bytes).unwrap();
                let value = u32::from_be_bytes(bytes) + delta;
                resource.seek(SeekFrom::Start(0)).unwrap();
                resource.write_all(&value.to_be_bytes()).unwrap();
                service.send::<Value>(&value).await.unwrap();
                service.send::<Queued>(&123).await.unwrap();

                let delta = service.recv::<Read>().await.unwrap();
                resource.seek(SeekFrom::Start(0)).unwrap();
                resource.read_exact(&mut bytes).unwrap();
                let value = u32::from_be_bytes(bytes) + delta;
                resource.seek(SeekFrom::Start(0)).unwrap();
                resource.write_all(&value.to_be_bytes()).unwrap();
                service.send::<Value>(&value).await.unwrap();
                drop(service.recv::<Loan>().await.unwrap());
            };
            async {
                let db = owner.recv::<Loan>().await.unwrap();
                owner.send::<Loan>(db).await.unwrap();
                let mut db = owner.recv::<Loan>().await.unwrap();

                // A test observation, not a protocol authority: establish that
                // no sender runtime or address space remains before using DB.
                hibana_runtime::race(
                    async {
                        while child.0.as_mut().unwrap().try_wait().unwrap().is_none() {
                            hibana_runtime::host::sleep(Duration::from_millis(1))
                                .await
                                .unwrap();
                        }
                        Ok::<(), std::io::Error>(())
                    },
                    hibana_runtime::host::deadline(Duration::from_secs(3)),
                )
                .await
                .unwrap();
                let output = child.0.take().unwrap().wait_with_output().unwrap();
                assert!(
                    output.status.success(),
                    "native child failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                for line in String::from_utf8(output.stdout).unwrap().lines() {
                    std::eprintln!("native worker: {line}");
                }
                assert_eq!(db.recv::<Queued>().await.unwrap(), 123);
                db.send::<Read>(&5).await.unwrap();
                assert_eq!(db.recv::<Value>().await.unwrap(), 49);
                owner.send::<Loan>(db).await.unwrap();
            };
            Ok(())
        }
        .await
        .unwrap();
        let mut bytes = [0; 4];
        resource.seek(SeekFrom::Start(0)).unwrap();
        resource.read_exact(&mut bytes).unwrap();
        assert_eq!(u32::from_be_bytes(bytes), 49);
    }
    // Every issued view and child has retired before the native queue fence.
    // Keep the physical binding alive through that fence.
    drop(mailboxes);

    Ok(())
}

#[hibana_runtime::main]
#[test]
#[ignore = "separate process entrypoint exercised by the parent native proof"]
async fn worker_process() -> std::io::Result<()> {
    let parent: u32 = std::env::var("HIBANA_NATIVE_PARENT")
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(parent, std::process::id());
    std::println!("pid={} parent={parent}", std::process::id());
    let directory = std::path::PathBuf::from(std::env::var_os("HIBANA_NATIVE_DIRECTORY").unwrap());
    let descriptors: Vec<_> = std::env::var("HIBANA_NATIVE_DESCRIPTORS")
        .unwrap()
        .split(';')
        .map(|item| {
            let fields = item
                .split(',')
                .map(|field| field.parse::<i32>().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(fields.len(), 3);
            let role = u8::try_from(fields[0]).unwrap();
            let lane = u8::try_from(fields[1]).unwrap();
            assert!(fields[2] >= 0);
            // SAFETY: the parent uniquely passed these owned descriptors through
            // exec, preserving their numbers; no other child object owns them.
            let socket = unsafe { UnixDatagram::from_raw_fd(fields[2]) };
            ((role, lane), socket)
        })
        .collect();
    let observation_sockets: Vec<_> = descriptors
        .iter()
        .filter(|((role, _), _)| *role == 10)
        .map(|(_, socket)| socket.try_clone().unwrap())
        .collect();
    let io = NativeTransport::new(&directory, descriptors, None).unwrap();
    let worker_program = crate::runtime::program::project::<1>(&g::Program::<Global>::new());
    let db_program = crate::runtime::program::project::<10>(&g::Program::<Global>::new());
    let mut slab = vec![0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage.init().rendezvous(&mut slab, io).unwrap();
    assert!(rv.enter(SID, &db_program).is_err());
    let mut worker = rv.enter(SID, &worker_program).unwrap();
    let mut db = worker.recv::<Loan>().await.unwrap();
    db.send::<Read>(&3).await.unwrap();
    assert_eq!(db.recv::<Value>().await.unwrap(), 44);
    // Test observation only: force the unread-frame schedule without taking
    // the frame from the queue or changing any protocol state. The next DB
    // receive belongs to OWNER, after the ordinary Loan handoff below.
    hibana_runtime::race(
        async {
            loop {
                for socket in &observation_sockets {
                    let mut bytes = [0u8; 13];
                    // SAFETY: the socket is live and nonblocking; bytes is writable
                    // for its exact length. MSG_PEEK does not consume the datagram.
                    let length = unsafe {
                        libc::recv(
                            socket.as_raw_fd(),
                            bytes.as_mut_ptr().cast(),
                            bytes.len(),
                            libc::MSG_PEEK,
                        )
                    };
                    if length < 0 {
                        assert_eq!(
                            std::io::Error::last_os_error().kind(),
                            std::io::ErrorKind::WouldBlock
                        );
                        continue;
                    }
                    assert_eq!(length, 13);
                    assert_eq!(bytes[..4], SID.raw().to_be_bytes());
                    assert_eq!(bytes[5..7], [2, 10]);
                    assert_eq!(bytes[9..13], 123u32.to_be_bytes());
                    std::println!("unread service frame observed before Endpoint return");
                    return Ok::<(), std::io::Error>(());
                }
                hibana_runtime::host::sleep(Duration::from_millis(1))
                    .await
                    .unwrap();
            }
        },
        hibana_runtime::host::deadline(Duration::from_secs(3)),
    )
    .await
    .unwrap();
    worker.send::<Loan>(db).await.unwrap();

    Ok(())
}

#[hibana_runtime::main]
#[test]
async fn dropping_a_view_pending_send_cannot_publish_its_old_payload() -> std::io::Result<()> {
    type Message = g::Msg<1, u32>;
    type Begin = g::Msg<2, ()>;
    type Loan = g::Msg<3, hibana::Endpoint<'static, 2>>;
    type Steps = g::Seq<
        g::Send<0, 1, Begin>,
        g::Seq<g::Send<2, 1, Message>, g::Seq<g::Send<0, 3, Loan>, g::Send<3, 0, Loan>>>,
    >;
    // Four source events give this projection's lane upper bound.
    const LANES: usize = g::ProgramProjection::<Steps, 4>::SOURCE_EFF_LIST.len();
    let global = g::Program::<Steps>::new();
    let owner_program = crate::runtime::program::project::<0>(&global);
    let resource_program = crate::runtime::program::project::<2>(&global);
    let target_program = crate::runtime::program::project::<1>(&global);
    let mailboxes = Mailboxes::new(&[0, 1, 2, 3], LANES).unwrap();
    // SAFETY: this fixture owns one physical resource and its only issuer.
    let binding = unsafe { crate::runtime::transport::EndpointBinding::new() };
    let source_io = NativeTransport::new(
        mailboxes.directory(),
        mailboxes.descriptors(&[0, 2]).unwrap(),
        Some((2, &binding)),
    )
    .unwrap();
    let target_io = NativeTransport::new(
        mailboxes.directory(),
        mailboxes.descriptors(&[1]).unwrap(),
        None,
    )
    .unwrap();
    let mut source_slab = vec![0; 64 * 1024];
    let mut target_slab = vec![0; 64 * 1024];
    let mut source_storage = SessionKitStorage::uninit();
    let mut target_storage = SessionKitStorage::uninit();
    let source_rv = source_storage
        .init()
        .rendezvous(&mut source_slab, source_io)
        .unwrap();
    let target_rv = target_storage
        .init()
        .rendezvous(&mut target_slab, target_io)
        .unwrap();
    let sid = SessionId::new(9013);
    let mut owner = source_rv.enter(sid, &owner_program).unwrap();
    let mut resource = source_rv.enter(sid, &resource_program).unwrap();
    let mut target = target_rv.enter(sid, &target_program).unwrap();
    {
        // This is real protocol Pending: the same actor's owner view must
        // first send Begin. It does not depend on a reactor's first poll.
        let mut send = core::pin::pin!(resource.send::<Message>(&7));
        let mut cx = core::task::Context::from_waker(core::task::Waker::noop());
        assert!(send.as_mut().poll(&mut cx).is_pending());
    }
    let receivers = mailboxes.descriptors(&[1]).unwrap();
    let mut packet = [0; 64];
    for (_, receiver) in receivers {
        assert_eq!(
            receiver.recv(&mut packet).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    owner.send::<Begin>(&()).await.unwrap();
    target.recv::<Begin>().await.unwrap();
    resource.send::<Message>(&8).await.unwrap();
    assert_eq!(target.recv::<Message>().await.unwrap(), 8);
    Ok(())
}

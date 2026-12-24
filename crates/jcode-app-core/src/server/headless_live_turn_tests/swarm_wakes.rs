// Purpose: Check that every swarm message which finds its session briefly held still starts a turn.
// Invariants: A wake runs once, after the holder lets go, and is never left in an idle queue.
//! Every message that must wake a swarm member runs a turn even when it
//! arrives while something that runs no turn holds the agent.
use super::*;
use crate::protocol::CommDeliveryMode;
use crate::server::VersionedPlan;

const SWARM: &str = "swarm";
const PEER: &str = "peer";

#[derive(Clone, Copy, PartialEq)]
enum Wake {
    StalledTask,
    LaneEdit,
    PlainWake,
    TaskWake,
    DirectMessage,
    AssignedTask,
    PlanProposal,
    RejectedProposal,
}

fn plan_item(assignee: Option<&str>) -> crate::plan::PlanItem {
    crate::plan::PlanItem {
        content: "parse the file".into(),
        status: "queued".into(),
        priority: "high".into(),
        id: "task".into(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: assignee.map(Into::into),
    }
}

async fn runs_once_the_holder_lets_go(wake: Wake) {
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let queues = Arc::new(RwLock::new(HashMap::from([(id.clone(), queue.clone())])));
    // The peer coordinates, except when the session receives a proposal.
    let coordinator = if wake == Wake::PlanProposal {
        &id
    } else {
        PEER
    };
    {
        let mut members = members.write().await;
        let woken = members.get_mut(&id).unwrap();
        woken.swarm_id = Some(SWARM.into());
        woken.swarm_enabled = true;
        let mut peer = woken.clone();
        peer.session_id = PEER.into();
        peer.event_tx = mpsc::unbounded_channel().0;
        members.insert(PEER.into(), peer);
        members.get_mut(coordinator).unwrap().role = "coordinator".into();
    }
    let both = HashSet::from([id.clone(), PEER.to_string()]);
    let swarms = Arc::new(RwLock::new(HashMap::from([(SWARM.into(), both.clone())])));
    let coordinators = Arc::new(RwLock::new(HashMap::from([(
        SWARM.to_string(),
        coordinator.to_string(),
    )])));
    let plans = Arc::new(RwLock::new(HashMap::new()));
    if matches!(wake, Wake::TaskWake | Wake::AssignedTask) {
        let assignee = (wake == Wake::TaskWake).then_some(id.as_str());
        plans.write().await.insert(
            SWARM.to_string(),
            VersionedPlan {
                items: vec![plan_item(assignee)],
                version: 1,
                participants: both,
                task_progress: HashMap::new(),
            },
        );
    }
    let connections = Arc::new(RwLock::new(HashMap::from([(
        "window".to_string(),
        crate::server::ClientConnectionInfo {
            client_id: "window".into(),
            session_id: id.clone(),
            client_instance_id: None,
            debug_client_id: None,
            connected_at: Instant::now(),
            last_seen: Instant::now(),
            is_processing: false,
            current_tool_name: None,
            terminal_env: Vec::new(),
            supports_user_response: false,
            ask_user_tx: None,
            disconnect_tx: mpsc::unbounded_channel().0,
        },
    )])));
    let context = Arc::new(RwLock::new(HashMap::new()));
    let (history, counter) = (Arc::default(), Arc::default());
    let (swarm_tx, _) = broadcast::channel(16);
    let (client_tx, _client_rx) = mpsc::unbounded_channel();
    let mutations = crate::server::SwarmMutationRuntime::default();

    let holder = agent.lock().await;
    match wake {
        Wake::StalledTask => {
            let task = crate::bus::BackgroundTaskStalled {
                elapsed_review: false,
                task_id: "bg-quiet".into(),
                tool_name: "bash".into(),
                display_name: None,
                session_id: id.clone(),
                stall_wake_seconds: 30,
                running_secs: 60.0,
                output_tail: "still working".into(),
                output_file: "quiet.output".into(),
                notify: false,
                wake: true,
            };
            crate::server::background_tasks::dispatch_background_task_stalled(
                &task, &sessions, &queues, &members, &swarms, &history, &counter, &swarm_tx,
            )
            .await;
        }
        Wake::LaneEdit => {
            let edit = crate::bus::LaneEdited {
                coordinator: PEER.into(),
                worker: id.clone(),
                lane: "parser".into(),
                summary: "added a task".into(),
            };
            let swarm = LiveTurnSwarmContext::new(&members, &swarms, &history, &counter, &swarm_tx);
            crate::server::background_tasks::dispatch_lane_edited(&edit, &sessions, &queues, swarm)
                .await;
        }
        Wake::PlainWake | Wake::TaskWake => {
            let task = if wake == Wake::TaskWake { "task" } else { "" };
            let target = (wake == Wake::PlainWake).then(|| id.clone());
            crate::server::comm_control::handle_comm_task_control(
                1,
                PEER.into(),
                "wake".into(),
                task.into(),
                target,
                None,
                &client_tx,
                &sessions,
                &queues,
                &connections,
                &members,
                &swarms,
                &plans,
                &coordinators,
                &history,
                &counter,
                &swarm_tx,
                &mutations,
            )
            .await;
        }
        Wake::DirectMessage => {
            crate::server::client_comm_message::handle_comm_message(
                1,
                PEER.into(),
                "hello".into(),
                Some(id.clone()),
                None,
                Some(CommDeliveryMode::Wake),
                None,
                None,
                None,
                false,
                &client_tx,
                &sessions,
                &queues,
                &members,
                &swarms,
                &Arc::default(),
                &history,
                &counter,
                &swarm_tx,
                &connections,
            )
            .await;
        }
        Wake::AssignedTask => {
            crate::server::comm_control::handle_comm_assign_task(
                1,
                PEER.into(),
                Some(id.clone()),
                Some("task".into()),
                None,
                &client_tx,
                &sessions,
                &queues,
                &connections,
                &members,
                &swarms,
                &plans,
                &coordinators,
                &history,
                &counter,
                &swarm_tx,
                &mutations,
            )
            .await;
        }
        Wake::PlanProposal => {
            crate::server::comm_plan::handle_comm_propose_plan(
                1,
                PEER.into(),
                vec![plan_item(None)],
                &client_tx,
                &members,
                &swarms,
                &context,
                &plans,
                &coordinators,
                &sessions,
                &queues,
                &history,
                &counter,
                &swarm_tx,
                &mutations,
            )
            .await;
        }
        Wake::RejectedProposal => {
            let key = format!("plan_proposal:{id}");
            let proposal = crate::server::SharedContext {
                key: key.clone(),
                value: "[]".into(),
                from_session: id.clone(),
                from_name: None,
                created_at: Instant::now(),
                updated_at: Instant::now(),
            };
            context
                .write()
                .await
                .insert(SWARM.to_string(), HashMap::from([(key, proposal)]));
            crate::server::comm_plan::handle_comm_reject_plan(
                1,
                PEER.into(),
                id.clone(),
                None,
                &client_tx,
                &members,
                &context,
                &coordinators,
                &sessions,
                &queues,
                &swarms,
                &history,
                &counter,
                &swarm_tx,
                &mutations,
            )
            .await;
        }
    }
    assert_eq!(queue.lock().unwrap().len(), 1);
    drop(holder);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !queue.lock().unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the wake sits in the queue of an idle session");
    if wake == Wake::AssignedTask {
        let plans = plans.read().await;
        assert_eq!(plans[SWARM].items[0].status, "queued", "the worker reports");
    }
}

#[tokio::test]
async fn stalled_task_warning_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::StalledTask).await;
}

#[tokio::test]
async fn lane_edit_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::LaneEdit).await;
}

#[tokio::test]
async fn swarm_wake_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::PlainWake).await;
}

#[tokio::test]
async fn swarm_task_wake_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::TaskWake).await;
}

#[tokio::test]
async fn direct_message_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::DirectMessage).await;
}

#[tokio::test]
async fn assigned_task_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::AssignedTask).await;
}

#[tokio::test]
async fn plan_proposal_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::PlanProposal).await;
}

#[tokio::test]
async fn rejected_proposal_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::RejectedProposal).await;
}

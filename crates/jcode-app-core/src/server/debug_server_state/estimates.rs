// Purpose: Estimate byte sizes of client connections, swarm members, shared context, file access, debug jobs and swarm events and count statuses.
// Invariants: Estimate from owned string and path lengths without serializing or locking.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_server_state/estimates.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// └── external: std [runtime]
use super::{
    ClientConnectionInfo, DebugJob, FileAccess, HashMap, SharedContext, SwarmEvent, SwarmMember,
};

pub(super) fn summarize_status_counts<'a>(
    statuses: impl Iterator<Item = &'a str>,
) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for status in statuses {
        *counts.entry(status.to_string()).or_insert(0) += 1;
    }
    counts
}

pub(super) fn estimate_client_connection_bytes(info: &ClientConnectionInfo) -> usize {
    info.client_id.len()
        + info.session_id.len()
        + info
            .client_instance_id
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
        + info
            .debug_client_id
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
}

pub(super) fn estimate_swarm_member_bytes(member: &SwarmMember) -> usize {
    member.session_id.len()
        + member.status.len()
        + member.detail.as_ref().map(|value| value.len()).unwrap_or(0)
        + member
            .friendly_name
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
        + member.role.len()
        + member
            .working_dir
            .as_ref()
            .map(|path| path_len(path))
            .unwrap_or(0)
        + member
            .swarm_id
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
}

pub(super) fn estimate_shared_context_bytes(context: &SharedContext) -> usize {
    context.key.len()
        + context.value.len()
        + context.from_session.len()
        + context
            .from_name
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
}

pub(super) fn estimate_file_access_bytes(access: &FileAccess) -> usize {
    access.session_id.len()
        + format!("{:?}", access.op).len()
        + access
            .summary
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
        + access.detail.as_ref().map(|value| value.len()).unwrap_or(0)
}

pub(super) fn estimate_debug_job_bytes(job: &DebugJob) -> usize {
    job.id.len()
        + job.command.len()
        + job
            .session_id
            .as_ref()
            .map(|value| value.len())
            .unwrap_or(0)
        + job.output.as_ref().map(|value| value.len()).unwrap_or(0)
        + job.error.as_ref().map(|value| value.len()).unwrap_or(0)
}

pub(super) fn estimate_swarm_event_bytes(event: &SwarmEvent) -> usize {
    struct ByteCount(usize);
    impl std::fmt::Write for ByteCount {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0 += text.len();
            Ok(())
        }

        fn write_char(&mut self, ch: char) -> std::fmt::Result {
            self.0 += ch.len_utf8();
            Ok(())
        }
    }

    let mut count = ByteCount(0);
    // A partial rendering is not comparable to a full event. Fall back to its inline size.
    match std::fmt::write(&mut count, format_args!("{event:?}")) {
        Ok(()) => count.0,
        Err(_) => std::mem::size_of_val(event),
    }
}

pub(super) fn path_len(path: &std::path::Path) -> usize {
    path.to_string_lossy().len()
}

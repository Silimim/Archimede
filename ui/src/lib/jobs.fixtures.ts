/** Job e step di esempio per i test (non inclusi nell'app). */
import type { JobStatus, StepStatus } from './bindings';
import type { Job, Step } from './jobs';

export function step(id: string, service: string, status: StepStatus): Step {
  return {
    id,
    service: {
      id: service,
      name: service.split('/').pop() ?? service,
      path: service,
      project: 'p',
    },
    label: 'Pull',
    resource: 'git',
    dependsOn: [],
    status,
    attempts: 1,
    note: null,
    error: null,
    data: {
      startBranch: null,
      startHead: null,
      switched: false,
      stash: null,
      stashRestored: false,
      pushed: [],
      digest: null,
      blockedBy: null,
    },
    startedAt: null,
    finishedAt: null,
  };
}

export function job(id: string, createdAt: number, status: JobStatus, steps: Step[] = []): Job {
  const counts = {
    pending: 0,
    queued: 0,
    running: 0,
    retrying: 0,
    succeeded: 0,
    failed: 0,
    skipped: 0,
    cancelled: 0,
    interrupted: 0,
  };
  for (const s of steps) counts[s.status]++;
  return {
    id,
    kind: 'pull',
    title: `Pull · ${id}`,
    nodeId: null,
    status,
    policy: 'continue_on_error',
    parentId: null,
    createdAt,
    startedAt: createdAt,
    finishedAt: status === 'running' ? null : createdAt + 1500,
    counts,
    steps,
    followups: { rollback: null, restoreStashes: null },
    canRetryFailed: counts.failed > 0 && status !== 'running',
    canResume: false,
    canRollback: false,
    pendingStashes: 0,
    logsPurged: false,
  };
}

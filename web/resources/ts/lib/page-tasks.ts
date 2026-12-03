export type TaskKind = 'page' | 'send';

export const SEND_GRACE_MS = 15_000;
const tasks = new Map<() => void, TaskKind>();

export function trackTask(stop: () => void, kind: TaskKind): () => void {
    tasks.set(stop, kind);
    return () => {
        tasks.delete(stop);
    };
}

export function endPageTasks(): void {
    for (const [stop, kind] of [...tasks]) {
        tasks.delete(stop);
        if (kind === 'send') {
            setTimeout(stop, SEND_GRACE_MS);
        } else {
            stop();
        }
    }
}

export function pageTaskCount(): number {
    return tasks.size;
}

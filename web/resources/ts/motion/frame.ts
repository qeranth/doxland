type Task = () => void;

interface Queue {
    reads: Task[];
    writes: Task[];
    scheduled: boolean;
    phase: 'idle' | 'read' | 'write';
}

const queue: Queue = { reads: [], writes: [], scheduled: false, phase: 'idle' };

function request(callback: () => void): void {
    if (typeof requestAnimationFrame === 'function') {
        requestAnimationFrame(callback);
        return;
    }
    setTimeout(callback, 16);
}

function run(tasks: readonly Task[]): void {
    for (const task of tasks) {
        try {
            task();
        } catch {
            continue;
        }
    }
}

function flush(): void {
    queue.scheduled = false;
    const reads = queue.reads;
    queue.reads = [];
    queue.phase = 'read';
    run(reads);
    const writes = queue.writes;
    queue.writes = [];
    queue.phase = 'write';
    run(writes);
    queue.phase = 'idle';
    if (queue.reads.length > 0 || queue.writes.length > 0) {
        schedule();
    }
}

function schedule(): void {
    if (!queue.scheduled) {
        queue.scheduled = true;
        request(flush);
    }
}

function settle<T>(work: () => T): { readonly task: Task; readonly done: Promise<T> } {
    let resolve: (value: T) => void = () => undefined;
    let reject: (reason: unknown) => void = () => undefined;
    const done = new Promise<T>((yes, no) => {
        resolve = yes;
        reject = no;
    });
    return {
        task: () => {
            try {
                resolve(work());
            } catch (error) {
                reject(error);
            }
        },
        done,
    };
}

export function measure<T>(work: () => T): Promise<T> {
    const made = settle(work);
    if (queue.phase === 'read') {
        made.task();
        return made.done;
    }
    queue.reads.push(made.task);
    schedule();
    return made.done;
}

export function mutate<T>(work: () => T): Promise<T> {
    const made = settle(work);
    if (queue.phase === 'write') {
        made.task();
        return made.done;
    }
    queue.writes.push(made.task);
    schedule();
    return made.done;
}

export function nextFrame(): Promise<number> {
    return new Promise((resolve) => {
        request(() => {
            resolve(typeof performance === 'object' ? performance.now() : Date.now());
        });
    });
}

export function framePhase(): Queue['phase'] {
    return queue.phase;
}

interface YieldingScheduler {
    readonly yield?: () => Promise<void>;
}

export function yieldTask(): Promise<void> {
    const scheduler: unknown = Reflect.get(globalThis, 'scheduler');
    const yielder = typeof scheduler === 'object' && scheduler !== null ? (scheduler as YieldingScheduler).yield : undefined;
    if (typeof yielder === 'function') {
        return Reflect.apply(yielder, scheduler, []) as Promise<void>;
    }
    return new Promise((resolve) => {
        setTimeout(resolve, 0);
    });
}

export function idle(work: () => void, timeout = 500): () => void {
    const requestIdle: unknown = Reflect.get(globalThis, 'requestIdleCallback');
    const cancelIdle: unknown = Reflect.get(globalThis, 'cancelIdleCallback');
    if (typeof requestIdle === 'function' && typeof cancelIdle === 'function') {
        const handle: unknown = Reflect.apply(requestIdle, globalThis, [work, { timeout }]);
        return () => {
            Reflect.apply(cancelIdle, globalThis, [handle]);
        };
    }
    const timer = setTimeout(work, 1);
    return () => {
        clearTimeout(timer);
    };
}

import { runWorker, type RunningWorker, type WorkerFactory, type WorkerReply } from './e2e-client';
import { parseWorkerMessage } from './e2e-protocol';
import { parsePhotoTaskResult, type PhotoTaskRequest, type PhotoTaskResult } from './photo-protocol';

export function startPhotoTask<T extends PhotoTaskResult['type']>(factory: WorkerFactory, request: PhotoTaskRequest, expected: T, transfer: Transferable[] = []): RunningWorker<Extract<PhotoTaskResult, { type: T }>> {
    return runWorker(
        factory,
        request,
        (data): WorkerReply<Extract<PhotoTaskResult, { type: T }>> => {
            const result = parsePhotoTaskResult(data);
            if (result !== null) {
                return result.type === expected ? { kind: 'result', value: result as Extract<PhotoTaskResult, { type: T }> } : null;
            }
            const message = parseWorkerMessage(data);
            return message?.type === 'failed' ? { kind: 'failed', value: message } : null;
        },
        () => undefined,
        transfer,
    );
}

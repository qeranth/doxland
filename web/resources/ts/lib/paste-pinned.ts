import { E2E_WORKER, MEDIA_WORKER, TEXT_WORKER } from 'virtual:doxland-client-assets';

import { pinnedWorkerFactory } from './e2e-client';
import { bindEncryptedDiff } from './e2e-diff';
import { bindReviewAttachment, type ReviewAttachment } from './e2e-report';
import { pastePath } from './e2e-view';
import { bindPhotoPage, type PhotoPageHandle } from './photo-view';

export function bindPinnedDiff(root: ParentNode): Promise<void> | null {
    return bindEncryptedDiff(root, { e2e: pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e'), text: pinnedWorkerFactory(TEXT_WORKER, 'doxland-text') });
}

export function bindPinnedAttachment(root: ParentNode): ReviewAttachment | null {
    return bindReviewAttachment(root, pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e'));
}

export function bindPublicPhotoPage(doc: Document, navigate: (url: string) => void): PhotoPageHandle | null {
    return bindPhotoPage(doc, { e2e: pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e'), media: pinnedWorkerFactory(MEDIA_WORKER, 'doxland-media'), opened: null, pasteId: pastePath(location.pathname)?.id ?? '', navigate });
}

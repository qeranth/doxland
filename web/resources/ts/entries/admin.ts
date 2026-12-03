import { E2E_WORKER, MEDIA_WORKER } from 'virtual:doxland-client-assets';

import { bindAdminForms } from '../lib/admin';
import { pinnedWorkerFactory } from '../lib/e2e-client';
import { bindModeratorReview } from '../lib/e2e-review';
import { bindPhotoReview } from '../lib/photo-review';

bindAdminForms(document);
if (document.getElementById('doxland-review-token') !== null) {
    bindModeratorReview(document, pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e'));
}
if (document.getElementById('doxland-review-photo') !== null) {
    void bindPhotoReview(document, pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e'), pinnedWorkerFactory(MEDIA_WORKER, 'doxland-media'));
}

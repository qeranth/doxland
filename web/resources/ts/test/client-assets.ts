const pinned = (name: string): { readonly url: string; readonly integrity: string } => ({ url: `/build/assets/${name}-test.js`, integrity: `sha384-${'A'.repeat(64)}` });

export const E2E_WORKER = pinned('e2e');
export const TEXT_WORKER = pinned('text');
export const INTEL_WORKER = pinned('intel');
export const MEDIA_WORKER = pinned('media');
export const DM_WORKER = null;

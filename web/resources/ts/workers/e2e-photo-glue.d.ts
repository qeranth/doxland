declare module 'virtual:doxland-e2e-photo' {
    export class PhotoPlan {
        private constructor();
        free(): void;
        header(): Uint8Array;
        body_len(): number;
        chunk_count(): number;
        info(label: string): Uint8Array;
        commit_message(): Uint8Array;
        body(image: Uint8Array): Uint8Array;
        chunk_nonce(index: number): Uint8Array;
        chunk_aad(index: number): Uint8Array;
        assemble(commitment: Uint8Array, chunks: Uint8Array): Uint8Array;
    }

    export class PhotoView {
        private constructor();
        free(): void;
        header(): Uint8Array;
        id(): Uint8Array;
        att_id(): Uint8Array;
        att_salt(): Uint8Array;
        variant(): number;
        body_len(): number;
        chunk_count(): number;
        info(label: string): Uint8Array;
        commit_message(): Uint8Array;
        commitment(): Uint8Array;
        chunk(index: number): Uint8Array;
        chunk_nonce(index: number): Uint8Array;
        chunk_aad(index: number): Uint8Array;
    }

    export class PhotoSetBuilder {
        constructor(root: Uint8Array);
        free(): void;
        add_photo(att_id: Uint8Array, content_type: number, orig_width: number, orig_height: number, alt: string): number;
        add_variant(photo: number, variant: number, width: number, height: number, body_len: number, envelope_id: Uint8Array): void;
        encode(max_count: number): Uint8Array;
    }

    export class PhotoSetView {
        private constructor();
        free(): void;
        root(): Uint8Array;
        count(): number;
        att_id(index: number): Uint8Array;
        content_type(index: number): number;
        orig_size(index: number): Uint32Array;
        alt(index: number): string;
        variants(index: number): Uint8Array;
        variant_size(index: number, variant: number): Uint32Array;
        variant_id(index: number, variant: number): Uint8Array;
    }

    export class ManifestPlan {
        private constructor();
        free(): void;
        header(): Uint8Array;
        info(label: string, context: Uint8Array): Uint8Array;
        aad(): Uint8Array;
        commit_message(): Uint8Array;
        record(): Uint8Array;
        assemble(commitment: Uint8Array, ciphertext: Uint8Array): Uint8Array;
    }

    export class ManifestView {
        private constructor();
        free(): void;
        header(): Uint8Array;
        paste_envelope_id(): Uint8Array;
        nonce(): Uint8Array;
        info(label: string, context: Uint8Array): Uint8Array;
        aad(): Uint8Array;
        commit_message(): Uint8Array;
        commitment(): Uint8Array;
        ciphertext(): Uint8Array;
    }

    export function photo_plan(att_id: Uint8Array, variant: number, att_salt: Uint8Array, nonce_prefix: Uint8Array, image_len: number): PhotoPlan;
    export function parse_photo(bytes: Uint8Array): PhotoView;
    export function photo_id(bytes: Uint8Array): Uint8Array;
    export function photo_open_body(body: Uint8Array): Uint8Array;
    export function photo_slot_count(photos: number, cap: number): number;
    export function message_slot_count(photos: number): number;
    export function normalize_alt(text: string): string;
    export function manifest_plan(paste_envelope_id: Uint8Array, manifest_salt: Uint8Array, nonce: Uint8Array, set: PhotoSetBuilder, max_count: number): ManifestPlan;
    export function parse_manifest(bytes: Uint8Array): ManifestView;
    export function open_manifest_record(record: Uint8Array, max_count: number): PhotoSetView;
    export function open_photo_set(set: Uint8Array, max_count: number): PhotoSetView;
    export function photo_review_token(target: Uint8Array, key: Uint8Array): string;
}

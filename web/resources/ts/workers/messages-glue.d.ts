declare module 'virtual:doxland-messages-glue' {
    export function initSync(module: { module: BufferSource }): unknown;

    export function store_info(user: Uint8Array, store: string, record_id: string): Uint8Array;
    export function store_aad(user: Uint8Array, device: Uint8Array, store: string, record_id: string, version: bigint): Uint8Array;

    export class IdentityDraft {
        constructor(user: Uint8Array, aik_version: number, aik_seed: Uint8Array, aek_secret: Uint8Array);
        free(): void;
        aik_pub(): Uint8Array;
        aek_pub(): Uint8Array;
        dxid(): Uint8Array;
        aki1_info(): Uint8Array;
        aki1_aad(): Uint8Array;
        aki1_plaintext(): Uint8Array;
        aki1_assemble(nonce: Uint8Array, ciphertext: Uint8Array): Uint8Array;
    }

    export class Aki1View {
        private constructor();
        free(): void;
        aik_version(): number;
        nonce(): Uint8Array;
        ciphertext(): Uint8Array;
    }

    export class DxidView {
        private constructor();
        free(): void;
        user(): Uint8Array;
        aik_version(): number;
        aik_pub(): Uint8Array;
        aek_pub(): Uint8Array;
        aki1_info(): Uint8Array;
        aki1_aad(): Uint8Array;
    }

    export class Identity {
        private constructor();
        static open(dxid: DxidView, secrets: Uint8Array): Identity;
        free(): void;
        sign_roster(roster: Uint8Array): Uint8Array;
        log_entry(crew_id: Uint8Array, seq: bigint, prev: Uint8Array, minute: number, action: number, subject: Uint8Array, subject_dxid: Uint8Array | undefined, role: number): Uint8Array;
        epoch_record(crew_id: Uint8Array, epoch: number, kid: Uint8Array, log_seq: bigint, linked: boolean): Uint8Array;
        open_grant(grant: Uint8Array, crew_id: Uint8Array, epoch: number, kid: Uint8Array): Uint8Array;
        group_log_entry(group_id: Uint8Array, seq: bigint, prev: Uint8Array, minute: number, action: number, subject: Uint8Array, subject_dxid: Uint8Array | undefined, role: number): Uint8Array;
        group_epoch(group_id: Uint8Array, family_byte: number, epoch: number, gsk: Uint8Array | undefined, log_seq: bigint, members: Uint8Array, minute: number): Uint8Array;
        sign_group_state(group_id: Uint8Array, state_version: number, log_seq: bigint, name: string, topic: string, avatar: Uint8Array | undefined): SignedStateView;
    }

    export class RosterView {
        private constructor();
        free(): void;
        version(): bigint;
        count(): number;
        device_id(index: number): Uint8Array;
        ik(index: number): Uint8Array;
        sk(index: number): Uint8Array;
        added_day(index: number): number;
    }

    export class Device {
        private constructor();
        static create(user: Uint8Array, device_id: Uint8Array): Device;
        static restore(user: Uint8Array, device_id: Uint8Array, pickle: Uint8Array): Device;
        free(): void;
        ik(): Uint8Array;
        sk(): Uint8Array;
        pickle(): Uint8Array;
        one_time_keys(count: number): Uint8Array;
        fallback_key(): Uint8Array;
        mark_published(): void;
        outbound(peer_ik: Uint8Array, prekey: Uint8Array): Session;
        inbound(peer_ik: Uint8Array, olm: Uint8Array): Inbound;
        outbound_group(peer_ik: Uint8Array, prekey: Uint8Array): GroupChannel;
        inbound_group(peer_ik: Uint8Array, olm: Uint8Array): GroupInbound;
    }

    export class PrekeyView {
        private constructor();
        free(): void;
        kind(): number;
        key(): Uint8Array;
    }

    export class Session {
        private constructor();
        static restore(pickle: Uint8Array): Session;
        free(): void;
        pickle(): Uint8Array;
        session_id(): string;
        encrypt(plaintext: Uint8Array): Uint8Array;
        decrypt(olm_type: number, olm: Uint8Array): Uint8Array;
    }

    export class Inbound {
        private constructor();
        free(): void;
        session(): Session;
        plaintext(): Uint8Array;
    }

    export class DxdmView {
        private constructor();
        free(): void;
        olm_type(): number;
        sender_device(): Uint8Array;
        olm(): Uint8Array;
        prekey_identity(): Uint8Array;
        prekey_session_id(): string;
    }

    export class Opened {
        private constructor();
        free(): void;
        fk(): Uint8Array;
        record(): Uint8Array;
    }

    export class RecordView {
        private constructor();
        free(): void;
        kind(): number;
        sent_at(): bigint;
        message_id(): Uint8Array;
        from_user(): Uint8Array;
        to_user(): Uint8Array;
        text(): string;
        photo_set(): Uint8Array;
    }

    export class CrewLog {
        constructor(crew_id: Uint8Array);
        static resume(checkpoint: Uint8Array): CrewLog;
        free(): void;
        push(entry: Uint8Array, subject_dxid: Uint8Array | undefined): void;
        seq(): bigint;
        head(): Uint8Array;
        checkpoint(): Uint8Array;
        role(user: Uint8Array): number;
        member_aek(user: Uint8Array): Uint8Array;
        member_aik(user: Uint8Array): Uint8Array;
        member_version(user: Uint8Array): number;
        members(): Uint8Array;
        deleted(): boolean;
    }

    export class EpochView {
        private constructor();
        free(): void;
        epoch(): number;
        log_seq(): bigint;
        linked(): boolean;
        kid(): Uint8Array;
        rotator(): Uint8Array;
    }

    export class Akc1View {
        private constructor();
        free(): void;
        epoch(): number;
        nonce(): Uint8Array;
        ciphertext(): Uint8Array;
    }

    export class Cpe1View {
        private constructor();
        free(): void;
        epoch(): number;
        nonce(): Uint8Array;
        ciphertext(): Uint8Array;
    }

    export class Cpe1Record {
        private constructor();
        free(): void;
        key(): Uint8Array;
        revision(): number;
        title_record(): Uint8Array;
        title(): string;
    }

    export function aki1_parse(bytes: Uint8Array): Aki1View;
    export function dxid_parse(bytes: Uint8Array, user: Uint8Array): DxidView;
    export function roster_build(user: Uint8Array, aik_version: number, roster_version: bigint, devices: Uint8Array): Uint8Array;
    export function roster_verify(signed: Uint8Array, user: Uint8Array, aik_pub: Uint8Array, aik_version: number, min_version: bigint): RosterView;
    export function prekey_verify(dxok: Uint8Array, user: Uint8Array, device_id: Uint8Array, sk: Uint8Array): PrekeyView;
    export function dxdm_build(olm_type: number, sender_device: Uint8Array, olm: Uint8Array): Uint8Array;
    export function dxdm_parse(bytes: Uint8Array): DxdmView;
    export function record_text(message_id: Uint8Array, from_user: Uint8Array, to_user: Uint8Array, sent_at_ms: bigint, text: string): Uint8Array;
    export function record_photos(message_id: Uint8Array, from_user: Uint8Array, to_user: Uint8Array, sent_at_ms: bigint, text: string, photo_set: Uint8Array): Uint8Array;
    export function plaintext_seal(fk: Uint8Array, record: Uint8Array): Uint8Array;
    export function plaintext_open(bytes: Uint8Array): Opened;
    export function record_parse(record: Uint8Array): RecordView;
    export function frank(fk: Uint8Array, record: Uint8Array): Uint8Array;
    export function frank_check(fk: Uint8Array, record: Uint8Array, c_f: Uint8Array): boolean;
    export function safety_number(user_a: Uint8Array, aik_a: Uint8Array, user_b: Uint8Array, aik_b: Uint8Array): string;
    export function epoch_verify(record: Uint8Array, log: CrewLog): EpochView;
    export function link_open(link: Uint8Array, crew_id: Uint8Array, epoch: number, cck: Uint8Array, previous_kid: Uint8Array): Uint8Array;
    export function link_seal(crew_id: Uint8Array, epoch: number, cck: Uint8Array, previous: Uint8Array, nonce: Uint8Array): Uint8Array;
    export function epoch_kid(cck: Uint8Array, crew_id: Uint8Array, epoch: number): Uint8Array;
    export function grant_seal(recipient_aek: Uint8Array, crew_id: Uint8Array, epoch: number, recipient: Uint8Array, recipient_aik_version: number, kid: Uint8Array, cck: Uint8Array): Uint8Array;
    export function akc1_info(crew_id: Uint8Array, epoch: number): Uint8Array;
    export function akc1_aad(user: Uint8Array, crew_id: Uint8Array, epoch: number, kid: Uint8Array): Uint8Array;
    export function akc1_parse(bytes: Uint8Array): Akc1View;
    export function akc1_assemble(epoch: number, nonce: Uint8Array, ciphertext: Uint8Array): Uint8Array;
    export function cpe1_info(root_id: Uint8Array, epoch: number): Uint8Array;
    export function cpe1_aad(crew_id: Uint8Array, root_id: Uint8Array, epoch: number): Uint8Array;
    export function cpe1_record(key: Uint8Array, revision: number, title_record: Uint8Array): Uint8Array;
    export function cpe1_parse(bytes: Uint8Array): Cpe1View;
    export function cpe1_open_record(record: Uint8Array): Cpe1Record;
    export function cpe1_assemble(epoch: number, nonce: Uint8Array, ciphertext: Uint8Array): Uint8Array;

    export class GroupEpochView {
        private constructor();
        free(): void;
        epoch(): number;
        family(): number;
        kid(): Uint8Array;
        log_seq(): bigint;
        rotator(): Uint8Array;
        minute(): number;
        members(): Uint8Array;
        lists(user: Uint8Array): boolean;
    }

    export class GroupLog {
        constructor(family_byte: number, group_id: Uint8Array, log_id: Uint8Array);
        static resume(checkpoint: Uint8Array): GroupLog;
        free(): void;
        push(entry: Uint8Array, subject_dxid: Uint8Array | undefined): void;
        push_epoch(record: Uint8Array, members: Uint8Array): GroupEpochView;
        adopt_epoch(record: Uint8Array, members: Uint8Array): GroupEpochView;
        checkpoint(): Uint8Array;
        family(): number;
        epoch(): number;
        current(): GroupEpochView | undefined;
        seq(): bigint;
        head(): Uint8Array;
        role(user: Uint8Array): number;
        member_aik(user: Uint8Array): Uint8Array;
        member_aek(user: Uint8Array): Uint8Array;
        member_version(user: Uint8Array): number;
        members(): Uint8Array;
        successor(): Uint8Array | undefined;
        deleted(): boolean;
        check_state(state: SignedStateView, highest_seen: number): void;
        accept_share(share: KeyShareView, me: Uint8Array, sender_listed: boolean, now_minute: number): void;
        accept_invitation(invitation: InvitationView, me: Uint8Array, my_aik: Uint8Array): void;
    }

    export class SignedStateView {
        private constructor();
        static from_parts(content: Uint8Array, signature: Uint8Array): SignedStateView;
        free(): void;
        group(): Uint8Array;
        state_version(): number;
        log_seq(): bigint;
        editor(): Uint8Array;
        name(): string;
        topic(): string;
        avatar(): Uint8Array;
        content(): Uint8Array;
        signature(): Uint8Array;
    }

    export class GroupChannel {
        private constructor();
        static restore(pickle: Uint8Array): GroupChannel;
        free(): void;
        pickle(): Uint8Array;
        session_id(): string;
        encrypt(plaintext: Uint8Array): Uint8Array;
        decrypt(olm_type: number, olm: Uint8Array): Uint8Array;
    }

    export class GroupInbound {
        private constructor();
        free(): void;
        channel(): GroupChannel;
        plaintext(): Uint8Array;
    }

    export class CopyView {
        private constructor();
        free(): void;
        olm_type(): number;
        sender_device(): Uint8Array;
        group(): Uint8Array;
        olm(): Uint8Array;
        prekey_identity(): Uint8Array;
        prekey_session_id(): string;
    }

    export class KeyShareView {
        private constructor();
        free(): void;
        group(): Uint8Array;
        family(): number;
        epoch(): number;
        from_user(): Uint8Array;
        to_user(): Uint8Array;
        parts(): number;
        state_key(): Uint8Array | undefined;
        kid(): Uint8Array | undefined;
        inbound(): GroupInboundSession;
    }

    export class InvitationView {
        private constructor();
        free(): void;
        group(): Uint8Array;
        inviter(): Uint8Array;
        to_user(): Uint8Array;
        state(): SignedStateView;
    }

    export class GroupSender {
        constructor(group_id: Uint8Array, family_byte: number, epoch: number, created_minute: number);
        static restore(pickle: Uint8Array): GroupSender;
        free(): void;
        pickle(): Uint8Array;
        session_id(): Uint8Array;
        epoch(): number;
        index(): number;
        expired(now_minute: number): boolean;
        shared(): Uint8Array;
        held_outside(recipients: Uint8Array): boolean;
        missing(recipients: Uint8Array): Uint8Array;
        mark_shared(device: Uint8Array): void;
        share(from_user: Uint8Array, to_user: Uint8Array, gsk: Uint8Array | undefined): Uint8Array;
    }

    export class GroupInboundSession {
        private constructor();
        static restore(pickle: Uint8Array): GroupInboundSession;
        free(): void;
        pickle(): Uint8Array;
        session_id(): Uint8Array;
        epoch(): number;
        first_known_index(): number;
        claims(): Uint8Array;
        absorb(other: GroupInboundSession): void;
        advance_to(index: number): boolean;
        decrypt(dxgm: Uint8Array, c_f: Uint8Array): OpenedGroupView;
    }

    export class OpenedGroupView {
        private constructor();
        free(): void;
        kind(): number;
        message_id(): Uint8Array;
        from_user(): Uint8Array;
        sender_device(): Uint8Array;
        epoch(): number;
        sent_at(): bigint;
        index(): number;
        text(): string;
        photo_set(): Uint8Array;
        record(): Uint8Array;
        fk(): Uint8Array;
    }

    export class MessageHeaderView {
        private constructor();
        free(): void;
        group(): Uint8Array;
        family(): number;
        epoch(): number;
        sender_device(): Uint8Array;
        session_id(): Uint8Array;
        index(): number;
    }

    export class Outgoing {
        private constructor();
        free(): void;
        c_f(): Uint8Array;
        fk(): Uint8Array;
        record(): Uint8Array;
        encrypt_direct(session: Session): Uint8Array;
        encrypt_group(sender: GroupSender, sender_device: Uint8Array, recipients: Uint8Array, now_minute: number): Uint8Array;
    }

    export function group_kid(gsk: Uint8Array, group_id: Uint8Array, epoch: number): Uint8Array;
    export function group_new_state_key(): Uint8Array;
    export function group_members(members: Uint8Array): Uint8Array;
    export function group_members_parse(list: Uint8Array): Uint8Array;
    export function group_clean_name(raw: string): string;
    export function group_clean_topic(raw: string): string;
    export function group_state_seal(gsk: Uint8Array, epoch: number, state: SignedStateView): Uint8Array;
    export function group_state_open(gsk: Uint8Array, bytes: Uint8Array, group_id: Uint8Array, epoch: number): SignedStateView;
    export function dxgk_build(olm_type: number, sender_device: Uint8Array, group_id: Uint8Array, olm: Uint8Array): Uint8Array;
    export function dxgk_parse(bytes: Uint8Array): CopyView;
    export function dxgm_parse(bytes: Uint8Array): MessageHeaderView;
    export function group_state_key_share(group_id: Uint8Array, epoch: number, from_user: Uint8Array, to_user: Uint8Array, gsk: Uint8Array): Uint8Array;
    export function group_key_share_open(plaintext: Uint8Array, sender_device: Uint8Array): KeyShareView;
    export function group_invitation_open(plaintext: Uint8Array): InvitationView;
    export function outgoing_group_text(message_id: Uint8Array, from_user: Uint8Array, group_id: Uint8Array, epoch: number, sent_at_ms: bigint, text: string): Outgoing;
}

import { el, query, queryAll } from './dom';
import { DmError, runDm, type DmEnvironment } from './dm-client';
import { dmEnvironment } from './dm-setup';
import { pinnedWorkerFactory, type PinnedScript } from './e2e-client';
import { CREW_TAG, UUID, type CrewItem, type CrewState } from './dm-protocol';
import type { SealSource } from './e2e-form';
import { parseFragment, rememberLink, secretItem } from './fragment';
import { t } from './i18n';
import { readIsland } from './islands';
import { readKeyring, unlockOrPrompt } from './keyring';
import { gateFor, type Preparer } from './submit-gate';

const ROOT = /^[A-Za-z0-9_-]{43}$/;
const CPE1 = /^[A-Za-z0-9_-]{782}$/;
const KEY = /^k2=([A-Za-z0-9_-]{43})$/;

export interface CrewRef {
    readonly tag: string;
    readonly id: string;
    readonly role: string;
    readonly rotationDue: boolean;
}

export function readCrew(root: ParentNode): CrewRef | null {
    const node = root.querySelector('[data-crew][data-tag][data-id]');
    if (!(node instanceof HTMLElement)) {
        return null;
    }
    const tag = node.dataset['tag'] ?? '';
    const id = node.dataset['id'] ?? '';
    const role = node.dataset['role'] ?? '';
    if (!CREW_TAG.test(tag) || !UUID.test(id) || !['owner', 'admin', 'member', ''].includes(role)) {
        return null;
    }
    return { tag, id, role, rotationDue: node.dataset['rotationDue'] === '1' };
}

export function stateText(state: CrewState): string | null {
    switch (state) {
        case 'failed':
            return t('crewRecordsFailed');
        case 'waiting_key':
            return t('crewWaitingKey');
        case 'waiting_admin':
            return t('crewWaitingAdmin');
        default:
            return null;
    }
}

function itemOf(node: HTMLElement): CrewItem | null {
    const root = node.dataset['root'] ?? '';
    const entry = node.dataset['entry'] ?? '';
    const epoch = Number(node.dataset['epoch']);
    return ROOT.test(root) && CPE1.test(entry) && Number.isSafeInteger(epoch) && epoch >= 1 ? { root, entry, epoch } : null;
}

export async function bindCrewPage(doc: Document, env: DmEnvironment): Promise<CrewState | null> {
    const crew = readCrew(doc);
    if (crew === null || crew.role === '') {
        return null;
    }
    const status = query(doc, '[data-crew-status]', HTMLElement);
    if (status !== null && crew.rotationDue) {
        status.textContent = t('crewRotating');
        status.hidden = false;
    }
    let state: CrewState;
    try {
        const synced = await runDm(env, { kind: 'crew_sync', tag: crew.tag, crew: crew.id, rotationDue: crew.rotationDue });
        state = synced.kind === 'crew' ? synced.state : 'failed';
    } catch (error) {
        state = error instanceof DmError && error.code === 'dm_locked' ? 'waiting_key' : 'failed';
    }
    const text = stateText(state);
    if (status !== null) {
        status.textContent = text ?? '';
        status.hidden = text === null;
    }
    if (state !== 'ok') {
        return state;
    }
    const rows = queryAll(doc, '[data-crew-paste][data-root][data-entry][data-epoch]', HTMLElement).slice(0, 100);
    const items = rows.map(itemOf);
    const valid = items.flatMap((item, index) => (item === null ? [] : [{ item, row: rows[index] }]));
    if (valid.length === 0) {
        return state;
    }
    const result = await runDm(env, { kind: 'crew_titles', tag: crew.tag, crew: crew.id, items: valid.map((entry) => entry.item) }).catch(() => null);
    if (result?.kind !== 'crew_titles') {
        return state;
    }
    valid.forEach((entry, index) => {
        const title = result.titles[index];
        const target = entry.row?.querySelector('[data-crew-title]');
        if (target instanceof HTMLElement && title !== null && title !== undefined) {
            target.textContent = title === '' ? t('e2eUntitled') : title;
            target.setAttribute('dir', 'auto');
        }
    });
    return state;
}

export interface CrewPasteIsland {
    readonly tag: string;
    readonly crew: string;
    readonly item: CrewItem;
}

export function readCrewPaste(): CrewPasteIsland | null {
    const value = readIsland('doxland-crew-key');
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const tag: unknown = Reflect.get(value, 'tag');
    const crew: unknown = Reflect.get(value, 'crew');
    const root: unknown = Reflect.get(value, 'root');
    const entry: unknown = Reflect.get(value, 'entry');
    const epoch: unknown = Reflect.get(value, 'epoch');
    if (typeof tag !== 'string' || !CREW_TAG.test(tag) || typeof crew !== 'string' || !UUID.test(crew) || typeof root !== 'string' || !ROOT.test(root) || typeof entry !== 'string' || !CPE1.test(entry) || typeof epoch !== 'number' || !Number.isSafeInteger(epoch) || epoch < 1) {
        return null;
    }
    return { tag, crew, item: { root, entry, epoch } };
}

export async function openCrewPaste(env: DmEnvironment, island: CrewPasteIsland, status: HTMLElement | null): Promise<boolean> {
    try {
        const result = await runDm(env, { kind: 'crew_open', tag: island.tag, crew: island.crew, item: island.item });
        if (result.kind !== 'crew_key') {
            return false;
        }
        rememberLink(`#${result.fragment}`);
        return true;
    } catch {
        if (status !== null) {
            status.textContent = t('crewWaitingKey');
        }
        return false;
    }
}

export class CrewPreparer implements Preparer {
    readonly order = 15;
    private prepared: { readonly id: string; readonly entry: string } | null = null;

    constructor(
        private readonly form: HTMLFormElement,
        private readonly crew: CrewRef,
        private readonly seal: SealSource,
        private readonly env: DmEnvironment,
        private readonly root: () => string | null,
        private readonly status: HTMLElement | null,
    ) {}

    private active(): boolean {
        return this.form.querySelector('input[type=radio][name=visibility][value=crew]:checked') !== null;
    }

    ready(): boolean {
        return !this.active() || (this.prepared !== null && this.prepared.id === (this.seal.sealedRevision()?.id ?? ''));
    }

    async prepare(): Promise<boolean> {
        if (!this.active()) {
            this.prepared = null;
            return true;
        }
        const sealed = this.seal.sealedRevision();
        const key = sealed === null ? null : KEY.exec(secretItem(parseFragment(sealed.fragment)) ?? '');
        const root = sealed === null ? null : sealed.revision === 0 ? sealed.id : this.root();
        if (sealed === null || key === null || root === null) {
            this.say(t('e2eSealFailed'));
            return false;
        }
        try {
            const synced = await runDm(this.env, { kind: 'crew_sync', tag: this.crew.tag, crew: this.crew.id, rotationDue: this.crew.rotationDue });
            if (synced.kind !== 'crew' || synced.state !== 'ok') {
                this.say(stateText(synced.kind === 'crew' ? synced.state : 'failed') ?? t('crewKeyFailed'));
                return false;
            }
            const result = await runDm(this.env, { kind: 'crew_entry', tag: this.crew.tag, crew: this.crew.id, root, key: key[1] ?? '', revision: sealed.revision, titleRecord: sealed.titleRecord });
            if (result.kind !== 'crew_entry') {
                return false;
            }
            this.prepared = { id: sealed.id, entry: result.entry };
            return true;
        } catch {
            this.say(t('crewKeyFailed'));
            return false;
        }
    }

    apply(): boolean {
        this.form.querySelector('[data-crew-fields]')?.remove();
        if (!this.active()) {
            return true;
        }
        const prepared = this.prepared;
        if (prepared === null || prepared.id !== (this.seal.sealedRevision()?.id ?? '')) {
            return false;
        }
        const box = el('div', { attrs: { 'data-crew-fields': '' } }, [el('input', { attrs: { type: 'hidden', name: 'crew_id', value: this.crew.id } }), el('input', { attrs: { type: 'hidden', name: 'crew_entry', value: prepared.entry } })]);
        box.hidden = true;
        this.form.append(box);
        return true;
    }

    reset(): void {
        this.form.querySelector('[data-crew-fields]')?.remove();
        this.prepared = null;
    }

    private say(text: string): void {
        if (this.status !== null) {
            this.status.textContent = text;
        }
    }
}

function crewRadio(form: HTMLFormElement): HTMLInputElement | null {
    return query(form, 'input[type=radio][name=visibility][value=crew][data-who-crew]', HTMLInputElement);
}

function crewRoot(form: HTMLFormElement): string | null {
    const root = query(form, 'fieldset[data-crew]', HTMLFieldSetElement)?.dataset['root'] ?? '';
    return ROOT.test(root) ? root : null;
}

export function bindCrewForm(form: HTMLFormElement, seal: SealSource, dmScript: PinnedScript): void {
    const crew = readCrew(form);
    const env = dmEnvironment(pinnedWorkerFactory(dmScript, 'doxland-dm'));
    const radio = crewRadio(form);
    if (crew === null || env === null || radio === null) {
        return;
    }
    const hint = radio.closest('label')?.querySelector('[data-crew-hint]') ?? null;
    const status = hint instanceof HTMLElement ? hint : null;
    gateFor(form).addPreparer(new CrewPreparer(form, crew, seal, env, () => crewRoot(form), status));
    void runDm(env, { kind: 'crew_sync', tag: crew.tag, crew: crew.id, rotationDue: crew.rotationDue })
        .then((synced) => {
            const state = synced.kind === 'crew' ? synced.state : 'failed';
            if (state !== 'ok') {
                if (status !== null) {
                    status.textContent = stateText(state) ?? t('crewWaitingKey');
                }
                return;
            }
            radio.dataset['crewArmed'] = '1';
            if (status !== null) {
                status.textContent = status.dataset['crewHint'] ?? '';
            }
            const protectable = query(form, 'input[type=radio][name=visibility]:not([value=public]):not([value=crew]):not(:disabled)', HTMLInputElement) !== null;
            if (protectable || radio.checked) {
                radio.disabled = false;
            }
        })
        .catch(() => {
            if (status !== null) {
                status.textContent = t('crewWaitingKey');
            }
        });
}

export async function openCrewFromIsland(doc: Document, dmScript: PinnedScript): Promise<boolean> {
    const env = dmEnvironment(pinnedWorkerFactory(dmScript, 'doxland-dm'));
    const island = readCrewPaste();
    if (env === null || island === null) {
        return false;
    }
    return openCrewPaste(env, island, query(doc, '[data-e2e-status]', HTMLElement));
}

export function startCrew(doc: Document, e2eScript: PinnedScript, dmScript: PinnedScript): void {
    const env = dmEnvironment(pinnedWorkerFactory(dmScript, 'doxland-dm'));
    const page = readKeyring();
    if (env === null || page === null) {
        return;
    }
    const e2e = pinnedWorkerFactory(e2eScript, 'doxland-e2e');
    const run = (): void => {
        void bindCrewPage(doc, env);
    };
    void unlockOrPrompt(doc, e2e, page, run);
}

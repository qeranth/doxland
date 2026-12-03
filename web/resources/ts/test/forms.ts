export interface NewFormOptions {
    readonly max?: number;
    readonly who?: 'public' | 'unlisted' | 'private';
    readonly guest?: boolean;
    readonly attrs?: string;
    readonly extra?: string;
    readonly invalid?: boolean;
    readonly pow?: boolean;
}

export function newPasteForm(options: NewFormOptions = {}): string {
    const who = options.who ?? 'public';
    const radio = (value: string, protectedChoice: boolean, guest = false): string =>
        `<label class="card"><input type="radio" name="visibility" value="${value}" ${who === value ? 'checked' : ''} ${protectedChoice ? 'disabled' : ''} ${guest ? 'data-who-guest' : ''}><span class="card-name">${value}</span></label>`;
    return (
        `<form method="post" action="/new" id="paste-form" class="form form-paste" data-content-max="${String(options.max ?? 2_097_152)}" data-e2e ${options.attrs ?? ''}>` +
        '<input type="hidden" name="_token" value="csrf-token-value-0123456789">' +
        '<input type="hidden" name="encrypted" value="0">' +
        `<input type="text" id="title" name="title" maxlength="120" ${options.invalid === true ? 'aria-invalid="true"' : ''}>` +
        '<textarea id="content" name="content" required></textarea><small class="hint counter" data-counter></small>' +
        '<fieldset class="who" data-who><legend>who can see it?</legend>' +
        radio('unlisted', true) +
        radio('public', false) +
        radio('private', true, options.guest === true) +
        '<p class="hint" data-who-nojs>without javascript only everyone</p>' +
        '<p class="who-note" data-who-note role="status" aria-live="polite" hidden></p></fieldset>' +
        '<details class="more" id="options"><summary>[ more options v ]</summary>' +
        '<select id="expiry" name="expiry"><option value="1M" selected>1M</option><option value="1h">1h</option><option value="never">never</option></select>' +
        '<fieldset><label><input type="radio" name="display" value="auto" checked id="display">auto</label><label><input type="radio" name="display" value="text">text</label><label><input type="radio" name="display" value="code">code</label></fieldset>' +
        '<select id="syntax" name="syntax"><option value="auto">auto</option><option value="text">text</option><option value="rust">rust</option><option value="go">go</option></select>' +
        '<label><input type="checkbox" name="burn_after_read" value="1" data-protect disabled>first view</label>' +
        '<input type="checkbox" id="limit-views" data-protect="views" disabled>' +
        '<div id="views-row" data-views-row hidden><input type="number" id="max_views" name="max_views" value="5" min="1" max="1000" disabled></div>' +
        '<input type="checkbox" id="use-password" data-protect="password" disabled>' +
        '<div id="password-row" data-password-row hidden><input type="password" id="paste-password" data-password><input type="password" id="paste-password-repeat" data-password-repeat></div>' +
        '<label data-comments-row><input type="checkbox" name="comments_enabled" value="1" checked>comments</label>' +
        '<button type="button" class="linkish" data-banner-insert data-banner-source="#title" data-banner-target="#content" hidden>[ big letters ]</button>' +
        '</details>' +
        (options.extra ?? '') +
        '<div class="submit"><button type="submit">[ create paste ]</button><span class="status" data-form-status aria-live="polite"></span></div>' +
        '</form>'
    );
}

export async function capture(form: HTMLFormElement, until: (check: () => boolean, timeoutMs?: number) => Promise<void>): Promise<FormData | null> {
    let captured: FormData | null = null;
    const status = form.querySelector('[data-form-status]');
    const listener = (event: SubmitEvent): void => {
        if (!event.defaultPrevented) {
            captured = new FormData(form);
            event.preventDefault();
        }
    };
    form.addEventListener('submit', listener);
    form.requestSubmit();
    try {
        await until(() => captured !== null || (status?.textContent ?? '').startsWith('[!]') || (status?.textContent ?? '').startsWith('[*] stopped'), 120_000);
    } finally {
        form.removeEventListener('submit', listener);
    }
    return captured;
}

export function tick(box: HTMLInputElement, checked = true): void {
    box.checked = checked;
    box.dispatchEvent(new Event('change', { bubbles: true }));
}

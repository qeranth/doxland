export const TEXT_KEYS = [
    'e2eEncrypting',
    'e2eSealed',
    'e2eTooLargeForRank',
    'e2eFailed',
    'e2eSealFailed',
    'e2eNoKey',
    'e2eNoAnchor',
    'e2eBadLink',
    'e2eNeedPassphrase',
    'e2eNoMemory',
    'e2eExpired',
    'e2eUnavailable',
    'e2eInputGeneric',
    'e2eInputContent',
    'e2eInputTitle',
    'e2eInputSyntax',
    'e2eInputExpiry',
    'e2eInputComment',
    'e2eInputPassphrase',
    'e2eInputPassphraseShort',
    'e2eInputParams',
    'e2eProgressKdf',
    'e2eProgressVerify',
    'e2eProgressDecrypt',
    'e2eProgressEncrypt',
    'e2eProgressCheck',
    'e2eProgressComments',
    'e2eProgressHistory',
    'e2eCancel',
    'e2eRetry',
    'e2eDecrypt',
    'e2eCancelledOpen',
    'e2eCancelledSeal',
    'e2eUntitled',
    'e2eMetaSyntax',
    'e2eBurnMismatch',
    'e2ePinned',
    'e2eCopyPinned',
    'e2eKeyHidden',
    'e2ePassphraseShare',
    'e2ePassphraseNeeded',
    'e2ePassphraseMismatch',
    'e2eSourcePassphrase',
    'e2eRestoring',
    'e2eRestored',
    'e2eRestoreFailed',
    'e2eCommentFailed',
    'e2eCommentUnbound',
    'e2eCommentSealing',
    'e2eCommentWaiting',
    'e2eAttachWorking',
    'e2eAttachDonePaste',
    'e2eAttachDoneComment',
    'e2eAttachPassphrase',
    'e2eAttachIncomplete',
    'e2eAttachCancelled',
    'editDecrypting',
    'editEncrypting',
    'editReady',
    'editLocked',
    'forkDecrypting',
    'forkReady',
    'viewDecrypting',
    'viewTruncated',
    'diffLoading',
    'diffFailed',
    'diffIdentical',
    'diffCoarse',
    'diffTruncated',
    'diffLegend',
    'qrNeedsKey',
    'qrReady',
    'qrDownload',
    'qrFailed',
    'passkeyStart',
    'passkeyWorking',
    'passkeyDone',
    'passkeyStepUpDone',
    'passkeyCancelled',
    'passkeyUnsupported',
    'passkeyExpired',
    'passkeyFailed',
    'reviewOpening',
    'reviewOpened',
    'reviewFailed',
    'verifyRunning',
    'verifyOk',
    'verifyMismatch',
    'verifyUnreachable',
    'verifyNoIntegrity',
    'verifyAllOk',
    'verifyDigestMismatch',
    'verifyMalformed',
    'verifyUnsupported',
    'copyManual',
    'draftRestored',
    'draftDiscard',
    'passwordMismatch',
    'passwordTooShort',
    'passwordTooLong',
    'passwordInvalid',
    'passwordIsUsername',
    'intelLoading',
    'intelFailed',
    'intelDegraded',
    'copyBlock',
    'copiedBlock',
    'viewCode',
    'blockPlainText',
    'blockAuto',
    'blockLog',
    'blockDiff',
    'blockValid',
    'blockErrorAt',
    'dataErrorUnexpectedCharacter',
    'dataErrorUnexpectedEnd',
    'dataErrorInvalidEscape',
    'dataErrorInvalidNumber',
    'dataErrorControlCharacter',
    'dataErrorDepth',
    'dataErrorTrailingContent',
    'dataErrorUnclosedTag',
    'dataErrorMismatchedTag',
    'dataErrorBadAttribute',
    'dataErrorDuplicateAttribute',
    'dataErrorBadReference',
    'dataErrorTabIndent',
    'dataErrorBadIndent',
    'dataErrorUnclosedQuote',
    'dataErrorUnclosedFlow',
    'dataErrorDuplicateKey',
    'dataErrorBadMapping',
    'dataErrorBadQuote',
    'dataErrorFieldCount',
    'blockDelimiter',
    'blockDelimiterComma',
    'blockDelimiterSemicolon',
    'blockDelimiterTab',
    'blockDelimiterPipe',
    'codeOutline',
    'obsBom',
    'obsCrlf',
    'obsMixed',
    'obsBidiWarning',
    'orderWaiting',
    'orderConfirming',
    'orderPaid',
    'orderExpired',
    'orderUnderpaid',
    'orderReview',
    'orderCancelled',
    'orderCredited',
    'orderRefunded',
    'orderReversed',
    'orderCountdown',
    'orderConfirmations',
    'orderProgress',
    'orderPollFailed',
    'orderStarsHandoff',
    'telegramWaiting',
    'telegramLinked',
    'telegramExpired',
    'telegramCountdown',
    'telegramPollFailed',
    'widgetInvalid',
    'widgetSending',
    'widgetConfirm',
    'widgetConfirmButton',
    'widgetAccountId',
    'toastOk',
    'toastCopiedLink',
    'toastCopiedText',
    'toastCopiedCode',
    'toastCopiedDeleteCode',
    'toastSaved',
    'toastUnsaved',
    'toastFollowed',
    'toastUnfollowed',
    'toastFailed',
    'toastThemeChanged',
    'toastKeysOn',
    'toastKeysOff',
    'shareCopied',
    'newUnprotected',
    'newProtectedNote',
    'newCheckRunning',
    'newCheckWaiting',
    'newCheckReady',
    'newCheckFailed',
    'newCheckRetry',
    'newCheckSkip',
    'metaAnonymous',
    'mentionSuggestions',
    'bannerTooLong',
    'bannerTooWide',
    'whenJustNow',
    'whenYesterday',
    'keysTitle',
    'keysSwitch',
    'keysMore',
    'keysStateOn',
    'keysStateOff',
    'keysOr',
    'keysActHelp',
    'keysActSearch',
    'keysActNew',
    'keysActTerminal',
    'keysActGoHome',
    'keysActGoBrowse',
    'keysActGoTrending',
    'keysActGoBest',
    'keysActGoFollowing',
    'keysActGoInbox',
    'keysActGoPastes',
    'keysActGoSettings',
    'keysActGoModeration',
    'keysActClose',
    'keysActNextItem',
    'keysActPrevItem',
    'keysActOpenItem',
    'keysActPreviewItem',
    'keysActNextPaste',
    'keysActCopy',
    'keysActShare',
    'keysActMenu',
    'keysActRaw',
    'keysActEdit',
    'keysActCodeView',
    'keysActReact',
    'keysActSubmit',
    'termTitle',
    'termClose',
    'termInputLabel',
    'termHelpHelp',
    'termHelpNew',
    'termHelpNext',
    'termHelpRandom',
    'termHelpOpen',
    'termHelpSearch',
    'termHelpBrowse',
    'termHelpLs',
    'termHelpCat',
    'termHelpWhoami',
    'termHelpInbox',
    'termHelpTheme',
    'termHelpLang',
    'termHelpKeys',
    'termHelpBanner',
    'termHelpHistory',
    'termHelpDate',
    'termHelpClear',
    'termHelpExit',
    'termHelpMore',
    'termOutUnknown',
    'termOutBadTarget',
    'termOutCatMore',
    'termOutCatNo',
    'termOutThemeRank',
    'termOutGuest',
    'termOutFailed',
    'termOutJoined',
    'termOutSignIn',
    'termOutEmpty',
    'authDeriving',
    'authSending',
    'authMissing',
    'authReload',
    'authUsername',
    'authFailed',
    'authCurrentWrong',
    'authNeedsBrowser',
    'authStopped',
    'keyringLocked',
    'keyringUnlock',
    'keyringPassword',
    'keyringWrong',
    'eggsKonami',
    'eggsTagline',
    'eggsSudo',
    'eggsXyzzy',
    'eggsRm',
    'eggsFortune1',
    'eggsFortune2',
    'eggsFortune3',
    'eggsFortune4',
    'eggsFortune5',
    'eggsFortune6',
    'eggsFortune7',
    'eggsFortune8',
    'eggsFortune9',
    'eggsFortune10',
    'eggsFortune11',
    'eggsFortune12',
    'photosDrop',
    'photosTooMany',
    'photosOffline',
    'photosNotInDrafts',
    'photosStatePreparing',
    'photosStateEncrypting',
    'photosStateUploading',
    'photosStateReady',
    'photosStateWaiting',
    'photosStateFailed',
    'photosRetry',
    'photosRemove',
    'photosLeft',
    'photosRight',
    'photosWaitingSubmit',
    'photosAltDefault',
    'photosDescribe',
    'photosSummaryProtected',
    'photosSummaryPublic',
    'photosFixFailed',
    'photosErrorFormat',
    'photosErrorTooLarge',
    'photosErrorPixels',
    'photosErrorDecode',
    'photosErrorLimit',
    'photosErrorSlots',
    'photosErrorMode',
    'photosErrorSuspended',
    'photosErrorStorage',
    'photosErrorUnavailable',
    'photosErrorExpired',
    'photosErrorNetwork',
    'photosErrorWorker',
    'photosErrorAlt',
    'photosShowAll',
    'photosUnreadable',
    'lightboxLabel',
    'lightboxPosition',
    'lightboxAscii',
    'lightboxPhoto',
    'lightboxDownload',
    'lightboxReport',
    'lightboxClose',
    'lightboxPrev',
    'lightboxNext',
    'lightboxCopyAscii',
    'lightboxMakePaste',
    'lightboxCopied',
    'lightboxOpening',
    'lightboxAsciiFailed',
    'lightboxZoomIn',
    'lightboxZoomOut',
    'messagesSending',
    'messagesSent',
    'messagesFailed',
    'messagesRetry',
    'messagesYou',
    'messagesTooLong',
    'messagesDevicesChanged',
    'messagesUnreadable',
    'messagesLocked',
    'messagesOffline',
    'messagesUnavailable',
    'messagesSafetyChanged',
    'messagesPaused',
    'messagesConfirmSafety',
    'messagesSafetyTitle',
    'messagesSafetyHint',
    'messagesMarkVerified',
    'messagesVerified',
    'messagesNoHistory',
    'messagesDeviceAdded',
    'messagesEvicted',
    'messagesSettingUp',
    'messagesReportSelect',
    'messagesReportTooMany',
    'messagesReportSending',
    'messagesReportFailed',
    'messagesDevicesFull',
    'messagesCannot',
    'messagesRequestPending',
    'messagesLimit',
    'messagesPhotos',
    'messagesAddPhotos',
    'messagesForgotten',
    'messagesResetDone',
    'messagesDeviceRemoved',
    'messagesWorking',
    'crewWaitingKey',
    'crewWaitingAdmin',
    'crewRecordsFailed',
    'crewConfirmSafety',
    'crewRotating',
    'crewMembersOnly',
    'crewChainBreak',
    'crewNoLink',
    'crewKeyFailed',
    'scrollLabel',
    'scrollCue',
    'liveShowNew',
    'stylePreview',
    'keyringOpening',
    'keyringKeep',
    'keyringKept',
    'keyringKeepFailed',
    'navLoaded',
    'navLoading',
    'navFailed',
    'navOffline',
    'navLeave',
    'navLeaveYes',
    'navStay',
    'navMyCrew',
    'messagesQueued',
    'messagesNotSent',
    'messagesDelete',
    'messagesDeferredFull',
    'messagesOff',
    'messagesOfflineWait',
    'messagesManageDevices',
    'messagesDeviceRemovedSetup',
    'messagesSetUpDevice',
    'meUnread',
    'lightboxInfo',
    'lightboxPositionSpoken',
    'copied',
    'photosNoDescription',
    'photosInfoSize',
    'photosInfoProtected',
] as const;

export const PLURAL_KEYS = ['lines', 'counterOver', 'diffAdded', 'diffRemoved', 'diffUnchanged', 'verifySomeFailed', 'remaining', 'remainingOver', 'metaReading', 'blockLines', 'blockRows', 'blockColumns', 'blockRowsShown', 'blockErrors', 'blockWarnings', 'blockFiles', 'obsInvisible', 'obsBidi', 'obsControls', 'orderSeen', 'counterNear', 'inboxUnread', 'followersCount', 'reactCount', 'whenMinutesAgo', 'whenHoursAgo', 'whenDaysAgo', 'whenInMinutes', 'whenInHours', 'whenInDays', 'photosAllowance', 'messagesNewBelow', 'messagesLeft'] as const;

export type MessageKey = (typeof TEXT_KEYS)[number];
export type PluralKey = (typeof PLURAL_KEYS)[number];
export type Params = Readonly<Record<string, string | number>>;

type Category = 'zero' | 'one' | 'two' | 'few' | 'many' | 'other';
type Forms = Readonly<Partial<Record<Category, string>>>;

interface Catalog {
    readonly source: Element | null;
    readonly raw: string;
    readonly locale: string;
    readonly texts: ReadonlyMap<string, string>;
    readonly plurals: ReadonlyMap<string, Forms>;
}

export const ISLAND_ID = 'doxland-i18n';
const CATEGORIES: readonly Category[] = ['zero', 'one', 'two', 'few', 'many', 'other'];
const LOCALE_TAG = /^[a-z]{2,3}(?:-[A-Za-z0-9]{2,8}){0,3}$/;
const KEY = /^[A-Za-z][A-Za-z0-9]{0,63}$/;
const PLACEHOLDER = /:([a-z][a-z0-9_]*)/g;
const BRACKET_LABEL = /\[ [^[\]\n]{1,80} \]/gu;
const MAX_ISLAND_CHARS = 262_144;
const MAX_MESSAGE_CHARS = 4096;

let cached: Catalog | null = null;
const numberFormats = new Map<string, Intl.NumberFormat>();
const clockFormats = new Map<string, Intl.NumberFormat>();
const pluralRules = new Map<string, Intl.PluralRules>();

function isRecord(value: unknown): value is Readonly<Record<string, unknown>> {
    return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isCategory(value: string): value is Category {
    return (CATEGORIES as readonly string[]).includes(value);
}

function documentLocale(): string {
    const lang = typeof document === 'object' ? document.documentElement.lang : '';
    return LOCALE_TAG.test(lang) ? lang : 'en';
}

function parseForms(value: Readonly<Record<string, unknown>>): Forms | null {
    const forms: Partial<Record<Category, string>> = {};
    for (const [category, text] of Object.entries(value)) {
        if (!isCategory(category) || typeof text !== 'string' || text.length > MAX_MESSAGE_CHARS) {
            return null;
        }
        forms[category] = text;
    }
    return typeof forms.other === 'string' ? forms : null;
}

function parseIsland(source: Element | null, raw: string): Catalog {
    const texts = new Map<string, string>();
    const plurals = new Map<string, Forms>();
    const empty: Catalog = { source, raw, locale: documentLocale(), texts, plurals };
    if (raw === '' || raw.length > MAX_ISLAND_CHARS) {
        return empty;
    }
    let data: unknown;
    try {
        data = JSON.parse(raw);
    } catch {
        return empty;
    }
    if (!isRecord(data) || typeof data['locale'] !== 'string' || !LOCALE_TAG.test(data['locale']) || !isRecord(data['messages'])) {
        return empty;
    }
    for (const [key, value] of Object.entries(data['messages'])) {
        if (!KEY.test(key)) {
            continue;
        }
        if (typeof value === 'string' && value.length <= MAX_MESSAGE_CHARS) {
            texts.set(key, value);
        } else if (isRecord(value)) {
            const forms = parseForms(value);
            if (forms !== null) {
                plurals.set(key, forms);
            }
        }
    }
    return { source, raw, locale: data['locale'], texts, plurals };
}

function catalog(): Catalog {
    const source = typeof document === 'object' ? document.getElementById(ISLAND_ID) : null;
    const raw = source?.textContent ?? '';
    if (cached === null || cached.source !== source || cached.raw !== raw) {
        cached = parseIsland(source, raw);
    }
    return cached;
}

export function currentLocale(): string {
    return catalog().locale;
}

export function formatNumber(value: number): string {
    const locale = currentLocale();
    let format = numberFormats.get(locale);
    if (format === undefined) {
        try {
            format = new Intl.NumberFormat(locale, { maximumFractionDigits: 0 });
        } catch {
            format = new Intl.NumberFormat('en', { maximumFractionDigits: 0 });
        }
        numberFormats.set(locale, format);
    }
    return format.format(value);
}

function clockDigits(value: number, digits: 1 | 2): string {
    const locale = currentLocale();
    const key = `${locale}|${String(digits)}`;
    let format = clockFormats.get(key);
    if (format === undefined) {
        const options: Intl.NumberFormatOptions = { minimumIntegerDigits: digits, maximumFractionDigits: 0, useGrouping: false };
        try {
            format = new Intl.NumberFormat(locale, options);
        } catch {
            format = new Intl.NumberFormat('en', options);
        }
        clockFormats.set(key, format);
    }
    return format.format(value);
}

export function formatClock(totalSeconds: number): { readonly minutes: string; readonly seconds: string } {
    const whole = Number.isSafeInteger(totalSeconds) && totalSeconds > 0 ? totalSeconds : 0;
    return { minutes: clockDigits(Math.floor(whole / 60), 1), seconds: clockDigits(whole % 60, 2) };
}

function pluralCategory(value: number): Category {
    const locale = currentLocale();
    let rules = pluralRules.get(locale);
    if (rules === undefined) {
        try {
            rules = new Intl.PluralRules(locale);
        } catch {
            rules = new Intl.PluralRules('en');
        }
        pluralRules.set(locale, rules);
    }
    const category = Number.isFinite(value) ? rules.select(Math.abs(value)) : 'other';
    return isCategory(category) ? category : 'other';
}

function substitute(template: string, params: Params): string {
    return template.replace(PLACEHOLDER, (whole, name: string) => {
        if (!Object.hasOwn(params, name)) {
            return whole;
        }
        const value = params[name];
        if (typeof value === 'number') {
            return formatNumber(value);
        }
        return typeof value === 'string' ? value : whole;
    });
}

export function t(key: MessageKey, params: Params = {}): string {
    const template = catalog().texts.get(key);
    return template === undefined ? key : substitute(template, params);
}

export function bracketed(label: string): string {
    return `[\u00a0${label}\u00a0]`;
}

export function keepLabels(text: string): string {
    return text.replace(BRACKET_LABEL, (label) => label.replaceAll(' ', '\u00a0'));
}

export function tn(key: PluralKey, count: number, params: Params = {}): string {
    const forms = catalog().plurals.get(key);
    if (forms === undefined) {
        return formatNumber(count);
    }
    const template = forms[pluralCategory(count)] ?? forms.other ?? '';
    return substitute(template, { ...params, count });
}

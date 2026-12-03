<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Vocabulary;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\RankTier;
use App\Core\Languages;
use App\Core\PowChallenges;
use App\Core\PrefetchRefused;
use App\Core\Ranks;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Http\Middleware\StartSession;
use App\Support\FormClaim;
use App\Support\FormTokens;
use App\Support\Http\Notices;
use App\Support\Http\Secrets;
use App\Support\Nav\Nav;
use App\Support\PasteExtras;
use App\Support\Refusals;
use App\View\JsonScript;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Log;

final class PasteCreateController extends Controller
{
    public const EXPIRIES = ['never', '10m', '1h', '1d', '1w', '1M', '1y'];

    public const VISIBILITIES = ['public', 'unlisted', 'private', 'crew'];

    public const CONTENT_MAX_BYTES = 2_097_152;

    public const TITLE_MAX_CHARS = 120;

    public const VAULT_ENTRY = '/\A[A-Za-z0-9_-]{842}\z/';

    public function __construct(
        private readonly CoreClient $core,
        private readonly Languages $languages,
        private readonly PowChallenges $pow,
        private readonly FormTokens $tokens,
        private readonly Ranks $ranks,
        private readonly SocialApi $social,
        private readonly PasteExtras $extras,
    ) {}

    public function create(Request $request): Response
    {
        $session = $request->session();
        if ($session->pull(ContestController::FRESH) !== true) {
            $session->forget(ContestController::ENTRY);
        }
        $tier = $this->ranks->tierFor($session, Actor::fromRequest($request));
        $values = ['expiry' => $tier->defaultExpiry] + self::defaults();
        $draft = self::forkDraft($request->session()->get('fork_draft'));
        if ($draft !== null) {
            $values = array_merge($values, [
                'title' => $draft['title'],
                'display' => $draft['display'],
                'syntax' => $draft['syntax'],
                'content' => $draft['content'],
                'visibility' => $draft['visibility'],
                'encrypted' => $draft['encrypted'],
                'fork_of' => $draft['fork_of'],
                'fork_rev' => $draft['fork_rev'],
            ]);
        }

        return $this->form($request, $values, [], 200, null, null, $draft['envelope'] ?? null, [], $tier);
    }

    /** @return array{fork_of: string, fork_rev: int, title: string, display: 'auto'|'text'|'code', syntax: string, visibility: string, content: string, envelope: string|null, encrypted: bool}|null */
    public static function forkDraft(mixed $draft): ?array
    {
        if (! is_array($draft)) {
            return null;
        }
        $forkOf = $draft['fork_of'] ?? null;
        $forkRev = $draft['fork_rev'] ?? null;
        $title = $draft['title'] ?? null;
        $syntax = $draft['syntax'] ?? null;
        $visibility = $draft['visibility'] ?? null;
        $content = $draft['content'] ?? null;
        $envelope = $draft['envelope'] ?? null;
        $encrypted = $draft['encrypted'] ?? null;
        if (! is_string($forkOf) || preg_match('/\A[0-9A-Za-z]{12}\z/', $forkOf) !== 1
            || ! is_int($forkRev) || $forkRev < 1 || $forkRev > PasteMeta::MAX_REVISION
            || ! is_string($title) || mb_strlen($title) > self::TITLE_MAX_CHARS
            || ! is_string($syntax) || preg_match('/\A[a-z0-9]{1,16}\z/', $syntax) !== 1
            || ! is_string($visibility) || ! in_array($visibility, self::VISIBILITIES, true)
            || ! is_string($content) || mb_strlen($content, '8bit') > self::CONTENT_MAX_BYTES
            || ($envelope !== null && (! is_string($envelope) || mb_strlen($envelope, '8bit') > self::CONTENT_MAX_BYTES))
            || ! is_bool($encrypted) || ($encrypted !== ($envelope !== null))) {
            return null;
        }
        $display = match (array_key_exists('display', $draft) ? $draft['display'] : self::impliedDisplay($syntax)) {
            'text' => 'text',
            'code' => 'code',
            default => 'auto',
        };

        return [
            'fork_of' => $forkOf,
            'fork_rev' => $forkRev,
            'title' => $title,
            'display' => $encrypted ? 'auto' : $display,
            'syntax' => $encrypted ? 'text' : self::formSyntax($display, $syntax, false),
            'visibility' => $visibility,
            'content' => $content,
            'envelope' => $envelope,
            'encrypted' => $encrypted,
        ];
    }

    public function store(Request $request): Response|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $session = $request->session();
        $values = self::input($request);
        $token = $request->request->get(FormTokens::FIELD);
        $tier = $this->ranks->tierFor($session, $actor);
        if ($values['expiry'] === '') {
            $values['expiry'] = $tier->defaultExpiry;
        }
        $checked = $this->tokens->check('paste', $token);
        if ($checked === null) {
            return $this->form($request, $values, [FormTokens::FIELD => ['form_expired']], 422, null, null, null, [], $tier);
        }
        [$errors, $fieldsMeta] = $this->validate($values, $actor, $tier);
        $pow = null;
        if ($tier->pow) {
            $pow = PowChallenges::solution($request->request->get('pow_challenge'), $request->request->get('pow_nonce'), 'paste');
            if ($pow === false) {
                $errors['_form'][] = 'pow_invalid';
                $pow = null;
            }
        }
        $password = $request->request->get('password');
        if ($password !== null && $password !== '') {
            $errors['password'][] = 'e2e_required';
        }
        $vaultEntry = $request->request->get('vault_entry');
        if ($vaultEntry === '') {
            $vaultEntry = null;
        }
        if ($vaultEntry !== null && (! is_string($vaultEntry) || preg_match(self::VAULT_ENTRY, $vaultEntry) !== 1
            || ! $actor->isUser() || ! self::isProtected($values))) {
            $errors['_form'][] = 'invalid';
            $vaultEntry = null;
        }
        $contest = ContestController::pendingEntry($session);
        if ($contest !== null && self::isProtected($values)) {
            $errors['visibility'][] = 'entry_not_public';
        }
        $extras = self::extras($request, $values, $actor, $tier);
        foreach ($extras['errors'] as $field => $codes) {
            $errors[$field] = [...($errors[$field] ?? []), ...$codes];
        }
        if ($values['content'] === '' && $extras['attachments'] !== [] && ! $values['encrypted']) {
            $errors['content'] = array_values(array_diff($errors['content'] ?? [], ['required']));
            if ($errors['content'] === []) {
                unset($errors['content']);
            }
        }
        if ($errors !== []) {
            $this->tokens->discard('paste', $token);

            return $this->form($request, $values, $errors, 422, null, null, null, $fieldsMeta, $tier);
        }

        $forkOf = $values['fork_of'] === null ? null : [
            'paste_id' => $values['fork_of'],
            'revision' => $values['fork_rev'],
            'unlock_token' => null,
        ];
        $body = [
            'title' => $values['title'],
            'content' => $values['content'],
            'syntax' => self::coreSyntax($values['display'], $values['syntax'], $values['encrypted']),
            'display' => $values['display'],
            'expiry' => $values['expiry'],
            'visibility' => $values['visibility'],
            'burn_after_read' => $values['burn_after_read'],
            'encrypted' => $values['encrypted'],
            'vault_entry' => is_string($vaultEntry) ? $vaultEntry : null,
            'comments_enabled' => $values['comments_enabled'] && ! $values['burn_after_read'] && $values['max_views'] === null,
            'pow' => $pow,
            'idempotency_key' => FormTokens::idempotencyKey($checked['token']),
            'max_views' => $values['max_views'],
            'fork_of' => $forkOf,
            'e2e' => null,
        ] + $extras['body'];
        $claim = $this->tokens->claim('paste', $token);

        return match ($claim->status) {
            FormClaim::ACQUIRED => $this->submit($request, $claim, $values, $body, $actor, $tier),
            FormClaim::DONE => $this->replay($request, $claim, (string) $claim->result, $body, $actor),
            FormClaim::PENDING => $this->form($request, $values, [FormTokens::FIELD => ['submission_pending']], 409, null, $claim->token, null, [], $tier),
            default => $this->form($request, $values, [FormTokens::FIELD => ['form_expired']], 422, null, null, null, [], $tier),
        };
    }

    /**
     * @param  array{title: string, content: string, display: string, syntax: string, expiry: string, visibility: string, burn_after_read: bool, comments_enabled: bool, encrypted: bool, max_views: int|null, fork_of: string|null, fork_rev: int|null, invalid: list<string>}  $values
     * @param  array<string, mixed>  $body
     */
    private function submit(Request $request, FormClaim $claim, array $values, array $body, Actor $actor, RankTier $tier): Response|RedirectResponse
    {
        $session = $request->session();
        try {
            $response = $this->core->post('/pastes', $body, $actor);
        } catch (CoreUnavailable $exception) {
            $this->tokens->release($claim, true);

            return $this->form($request, $values, ['_form' => ['unavailable']], 503, $exception->retryAfter, $claim->token, null, [], $tier);
        }

        if ($response->status === 201) {
            $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
            $deleteToken = self::deleteToken($response->json);
            if ($paste->isProtected() !== self::isProtected($values) || ($paste->isProtected() && ! $paste->encrypted)) {
                throw CoreUnavailable::malformed('visibility');
            }
            $this->tokens->complete($claim, $paste->id);
            $contest = ContestController::pendingEntry($session);
            if ($contest !== null && ! $paste->isProtected()) {
                $session->forget(ContestController::ENTRY);

                return $this->enterContest($request, $contest['week'], $paste->id, $actor);
            }

            return $this->created($request, $paste->id, $deleteToken, $paste->isProtected(), $paste->e2e?->mode === 'key_passphrase');
        }

        $code = $response->errorCode();
        if ($response->status === 409 && $code === 'idempotency_in_progress') {
            $this->tokens->release($claim, true);

            return $this->form($request, $values, [FormTokens::FIELD => ['submission_pending']], 409, max(1, $response->retryAfter() ?? 1), $claim->token, null, [], $tier);
        }
        $this->tokens->release($claim, false);
        if ($response->status === 422 || $response->status === 413) {
            Ranks::forget($session);
        }

        return match (true) {
            $response->status === 422 && $code === 'pow_invalid' => $this->form($request, $values, ['_form' => ['pow_invalid']], 422, null, null, null, [], $tier),
            $response->status === 422 && $code === 'idempotency_key_mismatch' => $this->form($request, $values, [FormTokens::FIELD => ['form_expired']], 422, null, null, null, [], $tier),
            $response->status === 422 => $this->form($request, $values, self::coreFieldErrors($response->fieldErrors()), 422, null, null, null, $response->fieldsMeta(), $tier),
            $response->status === 429 => $this->form($request, $values, ['_form' => ['rate_limited']], 429, max(1, $response->retryAfter() ?? 60), null, null, [], $tier),
            $response->status === 413 => $this->form($request, $values, ['content' => ['too_long']], 413, null, null, null, [], $tier),
            $response->status === 451 => $this->form($request, $values, ['_form' => ['blocked_content']], 451, null, null, null, [], $tier),
            $response->status === 403 && $code === 'banned' => $this->form($request, $values, ['_form' => ['banned']], 403, null, null, null, [], $tier),
            $response->status === 403 && $code === 'media_suspended' => $this->form($request, $values, ['attachments' => ['media_suspended']], 403, null, null, null, [], $tier),
            $response->status === 503 && in_array($code, CoreClient::DOMAIN_UNAVAILABLE, true) => $this->form($request, $values, ['attachments' => ['photo_unavailable']], 503, max(1, $response->retryAfter() ?? 30), null, null, [], $tier),
            $response->status === 409 && $code === 'crew_rotation_due' => $this->form($request, $values, ['visibility' => ['crew_rotation_due']], 409, null, null, null, [], $tier),
            $response->status === 409 && $code === 'not_forkable' => $this->form($request, $values, ['_form' => ['not_forkable']], 409, null, null, null, [], $tier),
            in_array($response->status, [403, 404, 410], true) && $values['fork_of'] !== null => $this->form($request, $values, ['_form' => ['fork_source_unavailable']], 409, null, null, null, [], $tier),
            default => throw CoreFailure::from($response),
        };
    }

    /** @param array<string, mixed> $body */
    private function replay(Request $request, FormClaim $claim, string $id, array $body, Actor $actor): Response|RedirectResponse
    {
        if ($actor->isUser()) {
            return redirect()->route($body['encrypted'] === true ? 'paste.token' : 'paste.show', ['id' => $id], 303);
        }
        if (! $this->tokens->replayOnce($claim)) {
            return redirect()->route('paste.token', ['id' => $id], 303);
        }
        try {
            $response = $this->core->post('/pastes', $body, $actor);
        } catch (CoreUnavailable) {
            return redirect()->route('paste.token', ['id' => $id], 303);
        }
        if ($response->status !== 201) {
            return redirect()->route('paste.token', ['id' => $id], 303);
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        $deleteToken = self::deleteToken($response->json);
        if ($paste->id !== $id) {
            $this->withdraw($paste->id, $deleteToken, $actor);

            return redirect()->route('paste.token', ['id' => $id], 303);
        }

        return $this->created($request, $id, $deleteToken, $paste->isProtected(), $paste->e2e?->mode === 'key_passphrase');
    }

    private function enterContest(Request $request, string $week, string $pasteId, Actor $actor): RedirectResponse
    {
        try {
            $entered = $this->social->enter($actor, $week, $pasteId);
        } catch (CoreUnavailable) {
            $entered = null;
        }
        if ($entered !== null && $entered->status === 201) {
            $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.contest.entered')]);
        } else {
            $request->session()->flash('notice', ['type' => 'error', 'text' => $entered !== null && Refusals::refusable($entered)
                ? Refusals::message($entered)
                : Text::get('common.errors.codes.contest_closed')]);
        }

        return redirect()->route('contest.week', ['week' => $week], 303);
    }

    private function withdraw(string $id, ?string $deleteToken, Actor $actor): void
    {
        $outcome = 'kept';
        if ($deleteToken !== null) {
            try {
                $outcome = $this->core->post('/pastes/'.$id.'/delete', ['delete_token' => $deleteToken], $actor)->ok() ? 'withdrawn' : 'kept';
            } catch (CoreUnavailable) {
                $outcome = 'kept';
            }
        }
        Log::warning('form replay created a second paste', ['event' => 'form_replay_duplicate', 'outcome' => $outcome]);
    }

    private function created(Request $request, string $id, ?string $deleteToken, bool $protected, bool $password): Response|RedirectResponse
    {
        if ($deleteToken === null && ! $protected) {
            Notices::flash($request, 'paste_created');

            return redirect()->route('paste.show', ['id' => $id], 303);
        }
        if (StartSession::isEphemeral($request)) {
            Secrets::carry($request, 'delete_token');

            return response()->view('paste.token', ['id' => $id, 'token' => $deleteToken, 'protected' => $protected, 'password' => $password]);
        }
        if ($deleteToken !== null) {
            $request->session()->flash('delete_token', ['paste_id' => $id, 'token' => $deleteToken]);
        }
        $request->session()->flash('created', ['paste_id' => $id, 'protected' => $protected, 'password' => $password]);

        return redirect()->route('paste.token', ['id' => $id], 303);
    }

    /**
     * @param  array{visibility: string, burn_after_read: bool, max_views: int|null, encrypted: bool}  $values
     * @return array{errors: array<string, list<string>>, body: array<string, mixed>, attachments: list<array<string, mixed>>}
     */
    public static function extras(Request $request, array $values, Actor $actor, RankTier $tier): array
    {
        $errors = ['attachments' => [], 'manifest' => [], 'visibility' => []];
        $body = [];
        $protected = self::isProtected($values);
        $attachments = PasteExtras::attachments($request->request->get('attachments'));
        $manifest = PasteExtras::manifest($request->request->get('manifest'));
        if ($attachments === false) {
            $errors['attachments'][] = 'invalid';
            $attachments = [];
        }
        if ($manifest === false) {
            $errors['manifest'][] = 'invalid_envelope';
            $manifest = null;
        }
        if ($attachments !== []) {
            $public = array_filter($attachments, static fn (array $item): bool => isset($item['upload']));
            if (! $actor->isUser()) {
                $errors['attachments'][] = 'account_required';
            } elseif ($protected && ($public !== [] || PasteExtras::bucket(count($attachments), PasteExtras::perPaste($tier)) !== count($attachments))) {
                $errors['attachments'][] = $public !== [] ? 'upload_mode' : 'slot_count';
            } elseif (! $protected && count($public) !== count($attachments)) {
                $errors['attachments'][] = 'upload_mode';
            } elseif (! $protected && count($attachments) > PasteExtras::perPaste($tier)) {
                $errors['attachments'][] = 'slot_count';
            } elseif (! $protected && config('doxland.public_photos') !== 'on') {
                $errors['attachments'][] = 'public_photos_off';
            }
            if ($protected && $manifest === null && $errors['manifest'] === []) {
                $errors['manifest'][] = 'required';
            }
            $body['attachments'] = $attachments;
        }
        if ($manifest !== null) {
            if (! $protected || $attachments === []) {
                $errors['manifest'][] = 'invalid_envelope';
            }
            $body['manifest'] = $manifest;
        }
        $crewId = PasteExtras::crewId($request->request->get('crew_id'));
        $crewEntry = PasteExtras::crewEntry($request->request->get('crew_entry'));
        $crewPublic = in_array($request->request->get('crew_public'), ['1', 'on', 'true'], true);
        if ($crewId === false || $crewEntry === false) {
            $errors['visibility'][] = 'crew_options';
        } elseif ($values['visibility'] === 'crew') {
            if (! $actor->isUser() || $crewId === null || $crewEntry === null || ! $values['encrypted']) {
                $errors['visibility'][] = 'crew_options';
            } elseif ($values['burn_after_read'] || $values['max_views'] !== null) {
                $errors['visibility'][] = 'crew_options';
            } else {
                $body['crew'] = ['id' => $crewId, 'mode' => 'members'];
                $body['crew_entry'] = $crewEntry;
            }
        } elseif ($crewPublic) {
            if (! $actor->isUser() || $crewId === null || $crewEntry !== null || $protected) {
                $errors['visibility'][] = 'crew_options';
            } else {
                $body['crew'] = ['id' => $crewId, 'mode' => 'public'];
            }
        } elseif ($crewEntry !== null) {
            $errors['visibility'][] = 'crew_options';
        }

        return ['errors' => array_filter($errors, static fn (array $codes): bool => $codes !== []), 'body' => $body, 'attachments' => $attachments];
    }

    /** @param array{visibility: string, burn_after_read: bool, max_views: int|null} $values */
    public static function isProtected(array $values): bool
    {
        return $values['visibility'] !== 'public' || $values['burn_after_read'] || $values['max_views'] !== null;
    }

    /** @param array<string, mixed> $json */
    private static function deleteToken(array $json): ?string
    {
        $token = $json['delete_token'] ?? null;
        if ($token !== null && (! is_string($token) || preg_match(PasteActionController::DELETE_TOKEN, $token) !== 1)) {
            throw CoreUnavailable::malformed('delete_token');
        }

        return $token;
    }

    /** @return array<string, list<string>> */
    public static function displayErrors(string $display, string $syntax, bool $encrypted): array
    {
        return match (true) {
            ! in_array($display, Vocabulary::VIEWS, true) => ['display' => ['unknown_display']],
            $encrypted && $display !== 'auto' => ['display' => ['encrypted_requires_auto']],
            $display !== 'code' && $syntax !== 'auto' && $syntax !== 'text' => ['syntax' => ['conflicts_display']],
            default => [],
        };
    }

    public static function impliedDisplay(string $syntax): string
    {
        return $syntax === 'auto' || $syntax === 'text' ? 'auto' : 'code';
    }

    public static function coreSyntax(string $display, string $syntax, bool $encrypted): string
    {
        return match (true) {
            $encrypted => 'text',
            $display === 'auto' => 'auto',
            $display === 'text' => 'text',
            default => $syntax,
        };
    }

    public static function formSyntax(string $display, string $syntax, bool $detected): string
    {
        return match ($display) {
            'auto' => 'auto',
            'text' => 'text',
            default => $detected ? 'auto' : $syntax,
        };
    }

    /**
     * @return array{title: string, content: string, display: string, syntax: string, expiry: string, visibility: string, burn_after_read: bool, comments_enabled: bool, encrypted: bool, max_views: int|null, fork_of: string|null, fork_rev: int|null}
     */
    public static function defaults(): array
    {
        return [
            'title' => '',
            'content' => '',
            'display' => 'auto',
            'syntax' => 'auto',
            'expiry' => 'never',
            'visibility' => 'public',
            'burn_after_read' => false,
            'comments_enabled' => true,
            'encrypted' => false,
            'max_views' => null,
            'fork_of' => null,
            'fork_rev' => null,
        ];
    }

    /**
     * @return array{title: string, content: string, display: string, syntax: string, expiry: string, visibility: string, burn_after_read: bool, comments_enabled: bool, encrypted: bool, max_views: int|null, fork_of: string|null, fork_rev: int|null, invalid: list<string>}
     */
    private static function input(Request $request): array
    {
        $body = $request->request;
        $invalid = [];
        $text = static function (string $field, string $default) use ($body, &$invalid): string {
            $value = $body->get($field);
            if ($value === null) {
                return $default;
            }
            if (! is_string($value)) {
                $invalid[] = $field;

                return $default;
            }

            return $value;
        };
        $flag = static fn (string $field): bool => in_array($body->get($field), ['1', 'on', 'true'], true);
        $maxViews = $text('max_views', '');
        $views = null;
        if ($maxViews !== '') {
            if (preg_match('/\A[1-9][0-9]{0,3}\z/', $maxViews) === 1 && (int) $maxViews <= PasteMeta::MAX_VIEWS) {
                $views = (int) $maxViews;
            } else {
                $invalid[] = 'max_views';
            }
        }
        $forkOf = $text('fork_of', '');
        $forkRev = $text('fork_rev', '');
        $fork = null;
        $forkRevision = null;
        if ($forkOf !== '' || $forkRev !== '') {
            if (preg_match('/\A[0-9A-Za-z]{12}\z/', $forkOf) === 1 && preg_match('/\A'.RevisionController::REVISION.'\z/', $forkRev) === 1) {
                $fork = $forkOf;
                $forkRevision = (int) $forkRev;
            } else {
                $invalid[] = 'fork_of';
            }
        }

        $syntax = $text('syntax', 'auto');

        return [
            'title' => $text('title', ''),
            'content' => str_replace("\r\n", "\n", $text('content', '')),
            'display' => $text('display', self::impliedDisplay($syntax)),
            'syntax' => $syntax,
            'expiry' => $text('expiry', ''),
            'visibility' => $text('visibility', ''),
            'burn_after_read' => $flag('burn_after_read'),
            'comments_enabled' => $flag('comments_enabled'),
            'encrypted' => $flag('encrypted'),
            'max_views' => $views,
            'fork_of' => $fork,
            'fork_rev' => $forkRevision,
            'invalid' => $invalid,
        ];
    }

    /**
     * @param  array{title: string, content: string, display: string, syntax: string, expiry: string, visibility: string, burn_after_read: bool, comments_enabled: bool, encrypted: bool, max_views: int|null, fork_of: string|null, fork_rev: int|null, invalid: list<string>}  $values
     * @return array{0: array<string, list<string>>, 1: array{content?: array{limit: int}, expiry?: array{allowed: list<string>}}}
     */
    private function validate(array $values, Actor $actor, RankTier $tier): array
    {
        $meta = [];
        $errors = [];
        foreach ($values['invalid'] as $field) {
            $errors[$field][] = 'invalid';
        }

        $title = $values['title'];
        if (! mb_check_encoding($title, 'UTF-8')) {
            $errors['title'][] = 'invalid_utf8';
        } elseif (mb_strlen($title) > self::TITLE_MAX_CHARS) {
            $errors['title'][] = 'too_long';
        } elseif ($values['encrypted'] && trim($title) !== '') {
            $errors['title'][] = 'encrypted_title_sealed';
        }

        $content = $values['content'];
        if ($content === '') {
            $errors['content'][] = 'required';
        } elseif (mb_strlen($content, '8bit') > $tier->contentBytes) {
            $errors['content'][] = 'too_long';
            $meta['content'] = ['limit' => $tier->contentBytes];
        } elseif (! mb_check_encoding($content, 'UTF-8')) {
            $errors['content'][] = 'invalid_utf8';
        } elseif (str_contains($content, "\0")) {
            $errors['content'][] = 'contains_nul';
        }

        if ($values['syntax'] !== 'auto' && ! in_array($values['syntax'], $this->languages->ids($actor), true)) {
            $errors['syntax'][] = 'unknown_syntax';
        } elseif ($values['encrypted'] && $values['syntax'] !== 'text' && $values['syntax'] !== 'auto') {
            $errors['syntax'][] = 'encrypted_requires_text';
        }
        $errors += self::displayErrors($values['display'], $values['syntax'], $values['encrypted']);
        if ($values['max_views'] !== null && $values['burn_after_read']) {
            $errors['max_views'][] = 'conflicts_burn';
        }
        if ($values['encrypted'] && $values['content'] !== '' && preg_match('/\A[A-Za-z0-9_-]+\z/', $values['content']) !== 1) {
            $errors['content'][] = 'invalid_envelope';
        }
        if (! in_array($values['expiry'], self::EXPIRIES, true)) {
            $errors['expiry'][] = 'unknown_expiry';
        } elseif (! in_array($values['expiry'], $tier->expiries, true)) {
            $errors['expiry'][] = 'rank_required';
            $meta['expiry'] = ['allowed' => $tier->expiries];
        }
        if (! in_array($values['visibility'], self::VISIBILITIES, true)) {
            $errors['visibility'][] = 'unknown_visibility';
        } elseif (($values['visibility'] === 'private' || $values['visibility'] === 'crew') && ! $actor->isUser()) {
            $errors['visibility'][] = 'private_requires_account';
        } elseif (self::isProtected($values) && ! $values['encrypted']) {
            $errors['content'][] = 'e2e_required';
        } elseif (! self::isProtected($values) && $values['encrypted']) {
            $errors['visibility'][] = 'e2e_not_public';
        }

        return [$errors, $meta];
    }

    /**
     * @param  array<string, list<string>>  $fields
     * @return array<string, list<string>>
     */
    private static function coreFieldErrors(array $fields): array
    {
        $known = ['title', 'content', 'display', 'syntax', 'expiry', 'visibility', 'password', 'burn_after_read', 'comments_enabled', 'encrypted', 'max_views', 'vault_entry', 'attachments', 'manifest'];
        $errors = [];
        foreach ($fields as $field => $codes) {
            $target = match (true) {
                in_array($field, $known, true) => $field,
                $field === 'e2e' => 'content',
                default => '_form',
            };
            $errors[$target] = [...($errors[$target] ?? []), ...$codes];
        }

        return $errors === [] ? ['_form' => ['invalid']] : $errors;
    }

    /**
     * @param  array<string, mixed>  $values
     * @param  array<string, list<string>>  $errors
     * @param  array{content?: array{limit: int}, expiry?: array{allowed: list<string>}}  $fieldsMeta
     */
    private function form(Request $request, array $values, array $errors, int $status, ?int $retryAfter, ?string $token, ?string $forkEnvelope, array $fieldsMeta, RankTier $tier): Response
    {
        $actor = Actor::fromRequest($request);
        $challenge = null;
        if ($tier->pow && Nav::prefetch($request)) {
            throw new PrefetchRefused;
        }
        if ($tier->pow) {
            try {
                $challenge = $this->pow->issue('paste', $actor);
            } catch (CoreUnavailable|CoreFailure) {
                $challenge = null;
            }
        }
        $headers = $retryAfter !== null ? ['Retry-After' => (string) $retryAfter] : [];
        $crew = $this->extras->formCrew($request->session(), $actor);
        $visibilities = $actor->isUser() ? ($crew === null ? ['public', 'unlisted', 'private'] : self::VISIBILITIES) : ['public', 'unlisted'];
        if (! in_array($values['visibility'] ?? null, $visibilities, true)) {
            $values['visibility'] = 'unlisted';
        }

        SecurityHeaders::allowCryptoWorker($request);
        SecurityHeaders::allowBlobImages($request);
        unset($values['invalid']);
        $maxViews = $values['max_views'] ?? null;
        $values['max_views'] = is_int($maxViews) ? (string) $maxViews : '';

        return response()->view('paste.new', [
            'values' => $values,
            'fieldErrors' => $errors,
            'retryAfter' => $retryAfter,
            'displays' => Vocabulary::VIEWS,
            'syntaxes' => ['auto' => Text::get('public.new.fields.syntax_auto')] + $this->languages->options($actor),
            'fork' => is_string($values['fork_of'] ?? null) && is_int($values['fork_rev'] ?? null)
                ? ['id' => $values['fork_of'], 'revision' => $values['fork_rev'], 'rev' => $values['fork_rev'], 'encrypted' => ($values['encrypted'] ?? false) === true]
                : null,
            'forkEnvelope' => $forkEnvelope === null ? null : JsonScript::encode($forkEnvelope),
            'cryptoWorker' => true,
            'expiries' => $tier->expiries,
            'visibilities' => $visibilities,
            'challenge' => $challenge,
            'powRequired' => $tier->pow,
            'contentMax' => $tier->contentBytes,
            'fieldsMeta' => $fieldsMeta,
            'guest' => ! $actor->isUser(),
            'formToken' => $token === null ? $this->tokens->issue('paste') : $this->tokens->reuse($token),
            'who' => $values['visibility'],
            'canPrivate' => $actor->isUser(),
            'contest' => ContestController::pendingEntry($request->session()),
            'termTitle' => null,
            'photos' => $this->extras->formPhotos($actor, $tier, self::isProtected([
                'visibility' => is_string($values['visibility'] ?? null) ? $values['visibility'] : 'public',
                'burn_after_read' => ($values['burn_after_read'] ?? false) === true,
                'max_views' => is_int($maxViews) ? $maxViews : null,
            ])),
            'crew' => $crew,
        ], $status, $headers);
    }
}

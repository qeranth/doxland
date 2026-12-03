<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Vocabulary;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\RankTier;
use App\Core\Data\Revision;
use App\Core\Data\Viewer;
use App\Core\Languages;
use App\Core\Ranks;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\FormClaim;
use App\Support\FormTokens;
use App\Support\Nav\Nav;
use App\Support\PasteExtras;
use App\View\JsonScript;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class PasteEditController extends Controller
{
    public const EXPIRIES = ['keep', 'never', '10m', '1h', '1d', '1w', '1M', '1y'];

    public const MESSAGE_MAX_CHARS = 200;

    private const FIELDS = ['title', 'content', 'display', 'syntax', 'visibility', 'expiry', 'message'];

    private ?string $crewRoot = null;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Languages $languages,
        private readonly FormTokens $tokens,
        private readonly Ranks $ranks,
        private readonly PasteExtras $extras,
    ) {}

    public function edit(Request $request, string $id): Response
    {
        $actor = Actor::fromRequest($request);
        [$paste, $viewer] = $this->meta($id, $actor);
        $this->assertEditable($paste, $viewer);
        $content = $this->content($request, $id, $actor);

        return $this->form($request, $paste, self::defaults($paste, $content), [], 200, null, null, $content);
    }

    public function update(Request $request, string $id): Response|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $session = $request->session();
        $values = self::input($request);
        $token = $request->request->get(FormTokens::FIELD);
        [$paste, $viewer] = $this->meta($id, $actor);
        if ($values['display'] === '') {
            $values['display'] = $paste->display;
        }
        if (! is_string($token) || $this->tokens->check('edit', $token) === null) {
            return $this->rerender($request, $paste, $values, [FormTokens::FIELD => ['form_expired']], 422, null, $actor);
        }
        $this->assertEditable($paste, $viewer);
        $tier = $this->ranks->tierFor($session, $actor);
        [$errors, $fieldsMeta] = $this->validate($values, $paste, $actor, $tier);
        $extras = PasteCreateController::extras($request, [
            'visibility' => $paste->visibility,
            'burn_after_read' => false,
            'max_views' => null,
            'encrypted' => $paste->encrypted,
        ], $actor, $tier);
        foreach ($extras['errors'] as $field => $codes) {
            $errors[$field] = [...($errors[$field] ?? []), ...$codes];
        }
        if ($errors !== []) {
            $this->tokens->discard('edit', $token);

            return $this->rerender($request, $paste, $values, $errors, 422, null, $actor, null, null, $fieldsMeta);
        }
        $claim = $this->tokens->claim('edit', $token);
        if ($claim->status === FormClaim::DONE) {
            $session->flash('notice', ['type' => 'info', 'text' => Text::get('validation.forms.revision_already_saved')]);

            return redirect()->route('paste.show', ['id' => $id], 303);
        }
        if ($claim->status === FormClaim::PENDING) {
            return $this->rerender($request, $paste, $values, [FormTokens::FIELD => ['submission_pending']], 409, null, $actor, $claim->token);
        }
        if (! $claim->isAcquired()) {
            return $this->rerender($request, $paste, $values, [FormTokens::FIELD => ['form_expired']], 422, null, $actor);
        }

        try {
            $response = $this->core->post('/pastes/'.$id.'/revisions', self::body($values, $paste) + $extras['body'], $actor);
        } catch (CoreUnavailable $exception) {
            $this->tokens->release($claim, true);

            return $this->rerender($request, $paste, $values, ['_form' => ['unavailable']], 503, null, $actor, $claim->token, $exception->retryAfter);
        }
        if ($response->status === 201) {
            $saved = Revision::fromArray(Json::object($response->json, 'revision'));
            $updated = PasteMeta::fromArray(Json::object($response->json, 'paste'));
            if ($saved->pasteId !== $id || $updated->id !== $id || $saved->revision !== $updated->revision || ! $saved->current) {
                $this->tokens->release($claim, false);

                throw CoreUnavailable::malformed('revision');
            }
            $this->tokens->complete($claim, $id.':'.$saved->revision);
            $session->flash('notice', ['type' => 'ok', 'text' => Text::get('public.edit.saved', ['revision' => $saved->revision])]);

            return redirect()->route('paste.show', ['id' => $id], 303);
        }
        $this->tokens->release($claim, false);

        return $this->failed($request, $paste, $values, $response, $actor);
    }

    /**
     * @param  array{title: string, content: string, display: string, syntax: string, visibility: string, expiry: string, message: string, base_revision: int|null, invalid: list<string>}  $values
     * @return array<string, mixed>
     */
    public static function body(array $values, PasteMeta $paste): array
    {
        $encrypted = $paste->encrypted;

        return [
            'base_revision' => (int) $values['base_revision'],
            'title' => $encrypted ? null : $values['title'],
            'content' => $encrypted && $values['content'] === '' ? null : $values['content'],
            'syntax' => $encrypted ? null : PasteCreateController::coreSyntax($values['display'], $values['syntax'], false),
            'display' => $encrypted || $values['display'] === $paste->display ? null : $values['display'],
            'visibility' => $values['visibility'] === $paste->visibility ? null : $values['visibility'],
            'expiry' => $values['expiry'],
            'message' => $encrypted ? '' : $values['message'],
            'e2e' => null,
        ];
    }

    /**
     * @param  array{title: string, content: string, display: string, syntax: string, visibility: string, expiry: string, message: string, base_revision: int|null, invalid: list<string>}  $values
     */
    private function failed(Request $request, PasteMeta $paste, array $values, CoreResponse $response, Actor $actor): Response
    {
        $code = $response->errorCode();
        if ($response->status === 409 && $code === 'revision_conflict') {
            $current = $response->errorPaste();
            $conflict = $current === null ? null : PasteMeta::fromArray($current);
            if ($conflict !== null && $conflict->id !== $paste->id) {
                throw CoreUnavailable::malformed('paste');
            }

            return $this->rerender($request, $conflict ?? $paste, $values, ['_form' => ['revision_conflict']], 409, (int) $values['base_revision'], $actor);
        }

        return match (true) {
            $response->status === 409 && in_array($code, ['no_change', 'not_editable', 'limit_reached'], true) => $this->rerender($request, $paste, $values, ['_form' => [(string) $code]], 409, null, $actor),
            $response->status === 422 => $this->rerender($request, $paste, $values, self::coreFieldErrors($response->fieldErrors()), 422, null, $actor, null, null, $response->fieldsMeta()),
            $response->status === 413 => $this->rerender($request, $paste, $values, ['content' => ['too_long']], 413, null, $actor),
            $response->status === 451 => $this->rerender($request, $paste, $values, ['_form' => ['blocked_content']], 451, null, $actor),
            $response->status === 429 => $this->rerender($request, $paste, $values, ['_form' => ['rate_limited']], 429, null, $actor, null, max(1, $response->retryAfter() ?? 60)),
            $response->status === 403 && $code === 'banned' => $this->rerender($request, $paste, $values, ['_form' => ['banned']], 403, null, $actor),
            $response->status === 403 && $code === 'media_suspended' => $this->rerender($request, $paste, $values, ['attachments' => ['media_suspended']], 403, null, $actor),
            $response->status === 503 && in_array($code, CoreClient::DOMAIN_UNAVAILABLE, true) => $this->rerender($request, $paste, $values, ['attachments' => ['photo_unavailable']], 503, null, $actor, null, max(1, $response->retryAfter() ?? 30)),
            $response->status === 409 && $code === 'crew_rotation_due' => $this->rerender($request, $paste, $values, ['visibility' => ['crew_rotation_due']], 409, null, $actor),
            default => throw CoreFailure::from($response),
        };
    }

    /** @return array{0: PasteMeta, 1: Viewer} */
    private function meta(string $id, Actor $actor): array
    {
        $response = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        $paste = RevisionController::paste($response, $id);
        $viewer = Viewer::fromArray(Json::object($response->json, 'viewer'));
        $this->crewRoot = $paste->visibility === 'crew' ? $viewer->e2eRoot : null;

        return [$paste, $viewer];
    }

    private function assertEditable(PasteMeta $paste, Viewer $viewer): void
    {
        if (! $viewer->isOwner) {
            throw CoreFailure::forbidden();
        }
        if ($paste->revision >= PasteMeta::MAX_REVISION) {
            throw CoreFailure::conflict('limit_reached');
        }
        if (! $viewer->canEdit || $paste->status !== 'active' || $paste->isEphemeral() || ($paste->encrypted && ! $paste->isV2())) {
            throw CoreFailure::conflict('not_editable');
        }
    }

    private function content(Request $request, string $id, Actor $actor): string
    {
        $response = $this->core->get('/pastes/'.$id.'/content', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        RevisionController::paste($response, $id);

        return Json::string($response->json, 'content', null, 2_097_152);
    }

    /** @return array{title: string, content: string, display: string, syntax: string, visibility: string, expiry: string, message: string, base_revision: int|null, invalid: list<string>} */
    private static function defaults(PasteMeta $paste, string $content): array
    {
        return [
            'title' => $paste->encrypted ? '' : $paste->title,
            'content' => $paste->encrypted ? '' : $content,
            'display' => $paste->display,
            'syntax' => $paste->encrypted ? 'text' : PasteCreateController::formSyntax($paste->display, $paste->syntax, $paste->syntaxDetected),
            'visibility' => $paste->visibility,
            'expiry' => 'keep',
            'message' => '',
            'base_revision' => $paste->revision,
            'invalid' => [],
        ];
    }

    /** @return array{title: string, content: string, display: string, syntax: string, visibility: string, expiry: string, message: string, base_revision: int|null, invalid: list<string>} */
    private static function input(Request $request): array
    {
        $body = $request->request;
        $invalid = [];
        $values = [];
        foreach (self::FIELDS as $field) {
            $value = $body->get($field);
            if ($value !== null && ! is_string($value)) {
                $invalid[] = $field;
                $value = null;
            }
            $values[$field] = $value ?? '';
        }
        $base = $body->get('base_revision');
        $revision = is_string($base) && preg_match('/\A(?:[1-9][0-9]?)\z/', $base) === 1 ? (int) $base : null;

        return [
            'title' => $values['title'],
            'content' => str_replace("\r\n", "\n", $values['content']),
            'display' => $values['display'],
            'syntax' => $values['syntax'] === '' ? 'auto' : $values['syntax'],
            'visibility' => $values['visibility'],
            'expiry' => $values['expiry'] === '' ? 'keep' : $values['expiry'],
            'message' => trim($values['message']),
            'base_revision' => $revision,
            'invalid' => $invalid,
        ];
    }

    /**
     * @param  array{title: string, content: string, display: string, syntax: string, visibility: string, expiry: string, message: string, base_revision: int|null, invalid: list<string>}  $values
     * @return array{0: array<string, list<string>>, 1: array{content?: array{limit: int}, expiry?: array{allowed: list<string>}}}
     */
    private function validate(array $values, PasteMeta $paste, Actor $actor, RankTier $tier): array
    {
        $errors = [];
        $meta = [];
        $limit = self::contentLimit($tier, $paste);
        foreach ($values['invalid'] as $field) {
            $errors[$field][] = 'invalid';
        }
        if ($values['base_revision'] === null) {
            $errors['_form'][] = 'form_expired';
        }
        $title = $values['title'];
        if (! mb_check_encoding($title, 'UTF-8')) {
            $errors['title'][] = 'invalid_utf8';
        } elseif (mb_strlen($title) > PasteCreateController::TITLE_MAX_CHARS) {
            $errors['title'][] = 'too_long';
        } elseif ($paste->encrypted && trim($title) !== '') {
            $errors['title'][] = 'encrypted_title_sealed';
        }
        $content = $values['content'];
        if ($content === '' && ! $paste->encrypted) {
            $errors['content'][] = 'required';
        } elseif (mb_strlen($content, '8bit') > $limit) {
            $errors['content'][] = 'too_long';
            $meta['content'] = ['limit' => $limit];
        } elseif (! mb_check_encoding($content, 'UTF-8')) {
            $errors['content'][] = 'invalid_utf8';
        } elseif (str_contains($content, "\0")) {
            $errors['content'][] = 'contains_nul';
        } elseif ($paste->encrypted && $content !== '' && preg_match('/\A[A-Za-z0-9_-]+\z/', $content) !== 1) {
            $errors['content'][] = 'invalid_envelope';
        }
        $syntax = $values['syntax'];
        if ($paste->encrypted) {
            if ($syntax !== 'text' && $syntax !== 'auto') {
                $errors['syntax'][] = 'encrypted_requires_text';
            }
        } elseif ($syntax !== 'auto' && ! in_array($syntax, $this->languages->ids($actor), true)) {
            $errors['syntax'][] = 'unknown_syntax';
        }
        $errors += PasteCreateController::displayErrors($values['display'], $syntax, $paste->encrypted);
        if (! in_array($values['visibility'], PasteCreateController::VISIBILITIES, true)) {
            $errors['visibility'][] = 'unknown_visibility';
        } elseif (! $paste->isProtected() && $values['visibility'] !== 'public') {
            $errors['visibility'][] = 'narrowing_requires_new_paste';
        } elseif ($paste->isProtected() && $values['visibility'] === 'public') {
            $errors['visibility'][] = 'e2e_not_public';
        } elseif (($paste->visibility === 'crew') !== ($values['visibility'] === 'crew')) {
            $errors['visibility'][] = 'crew_options';
        }
        if ($paste->isLegacy()) {
            $errors['_form'][] = 'legacy_read_only';
        }
        if (! in_array($values['expiry'], self::EXPIRIES, true)) {
            $errors['expiry'][] = 'unknown_expiry';
        } elseif ($values['expiry'] !== 'keep' && ! in_array($values['expiry'], $tier->expiries, true)) {
            $errors['expiry'][] = 'rank_required';
            $meta['expiry'] = ['allowed' => $tier->expiries];
        }
        $message = $values['message'];
        if (! mb_check_encoding($message, 'UTF-8') || preg_match('/[\p{Cc}\x{061C}\x{200E}\x{200F}\x{2028}-\x{202E}\x{2066}-\x{2069}]/u', $message) === 1) {
            $errors['message'][] = 'invalid';
        } elseif (mb_strlen($message) > self::MESSAGE_MAX_CHARS) {
            $errors['message'][] = 'too_long';
        } elseif ($paste->encrypted && $message !== '') {
            $errors['message'][] = 'encrypted_message_sealed';
        }

        return [$errors, $meta];
    }

    public static function contentLimit(RankTier $tier, PasteMeta $paste): int
    {
        return min(RankTier::MAX_CONTENT_BYTES, max($tier->contentBytes, $paste->sizeBytes));
    }

    /**
     * @param  array<string, list<string>>  $fields
     * @return array<string, list<string>>
     */
    private static function coreFieldErrors(array $fields): array
    {
        $known = [...self::FIELDS, 'e2e', 'attachments', 'manifest'];
        $errors = [];
        foreach ($fields as $field => $codes) {
            $target = in_array($field, $known, true) ? ($field === 'e2e' ? 'content' : $field) : '_form';
            $errors[$target] = [...($errors[$target] ?? []), ...$codes];
        }

        return $errors === [] ? ['_form' => ['invalid']] : $errors;
    }

    /**
     * @param  array{title: string, content: string, display: string, syntax: string, visibility: string, expiry: string, message: string, base_revision: int|null, invalid: list<string>}  $values
     * @param  array<string, list<string>>  $errors
     * @param  array{content?: array{limit: int}, expiry?: array{allowed: list<string>}}  $fieldsMeta
     */
    private function rerender(Request $request, PasteMeta $paste, array $values, array $errors, int $status, ?int $conflictBase, Actor $actor, ?string $token = null, ?int $retryAfter = null, array $fieldsMeta = []): Response
    {
        $envelope = null;
        if ($paste->encrypted) {
            try {
                $envelope = $this->content($request, $paste->id, $actor);
            } catch (CoreFailure|CoreUnavailable) {
                $envelope = null;
            }
            $values['content'] = '';
        }
        if ($conflictBase !== null) {
            $values['base_revision'] = $paste->revision;
        }

        return $this->form($request, $paste, $values, $errors, $status, $conflictBase, $token, $envelope, $retryAfter, $fieldsMeta);
    }

    /**
     * @param  array{title: string, content: string, display: string, syntax: string, visibility: string, expiry: string, message: string, base_revision: int|null, invalid: list<string>}  $values
     * @param  array<string, list<string>>  $errors
     * @param  array{content?: array{limit: int}, expiry?: array{allowed: list<string>}}  $fieldsMeta
     */
    private function form(Request $request, PasteMeta $paste, array $values, array $errors, int $status, ?int $conflictBase, ?string $token, ?string $content, ?int $retryAfter = null, array $fieldsMeta = []): Response
    {
        $actor = Actor::fromRequest($request);
        $tier = $this->ranks->tierFor($request->session(), $actor);
        unset($values['invalid']);
        SecurityHeaders::allowCryptoWorker($request);
        SecurityHeaders::allowBlobImages($request);
        if ($paste->encrypted || $paste->isProtected()) {
            Nav::classify($request, 'protected');
        }
        $headers = $retryAfter !== null ? ['Retry-After' => (string) $retryAfter] : [];
        $crew = $this->extras->formCrew($request->session(), $actor);
        if ($crew !== null && $paste->visibility === 'crew' && $this->crewRoot !== null) {
            $crew['root'] = $this->crewRoot;
        }

        $baseRevision = $values['base_revision'] ?? $paste->revision;
        unset($values['base_revision']);

        return response()->view('paste.edit', [
            'paste' => $paste,
            'values' => $values,
            'fieldErrors' => $errors,
            'retryAfter' => $retryAfter,
            'displays' => Vocabulary::VIEWS,
            'syntaxes' => $paste->encrypted ? ['text' => Text::get('public.syntax_text')] : $this->languages->options($actor),
            'expiries' => $tier->expiries,
            'contentMax' => self::contentLimit($tier, $paste),
            'fieldsMeta' => $fieldsMeta,
            'visibilities' => match (true) {
                $paste->visibility === 'crew' => ['crew'],
                $paste->isProtected() => ['unlisted', 'private'],
                default => ['public'],
            },
            'who' => $values['visibility'],
            'canPrivate' => true,
            'contest' => null,
            'termTitle' => null,
            'formToken' => $token === null ? $this->tokens->issue('edit') : $this->tokens->reuse($token),
            'baseRevision' => $baseRevision,
            'conflict' => $conflictBase !== null ? $paste : null,
            'conflictBase' => $conflictBase,
            'conflictDiff' => $conflictBase !== null && $conflictBase < $paste->revision
                ? route('paste.diff', ['id' => $paste->id, 'a' => $conflictBase, 'b' => $paste->revision])
                : null,
            'envelope' => $paste->encrypted && $content !== null ? JsonScript::encode($content) : null,
            'noindex' => true,
            'cryptoWorker' => true,
            'photos' => $this->extras->formPhotos($actor, $tier, $paste->isProtected()),
            'crew' => $crew,
        ], $status, $headers);
    }
}

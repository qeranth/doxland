<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\Comment;
use App\Core\Data\Grant;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\PhotoSet;
use App\Core\Data\Reactions;
use App\Core\Data\ViewContent;
use App\Core\Data\Viewer;
use App\Core\Languages;
use App\Core\PasteDocuments;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Http\ViewData\PasteMenu;
use App\Support\CodePrefs;
use App\Support\FormTokens;
use App\Support\Metrics;
use App\Support\Nav\Nav;
use App\Support\SiteUrl;
use App\Support\ViewGrants;
use App\Support\ViewSwitch;
use App\View\JsonScript;
use App\View\Text;
use Carbon\CarbonImmutable;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\HtmlString;

final class PasteViewController extends Controller
{
    public const COMMENTS_PER_PAGE = 50;

    public const CONFIRMATIONS = ['burn_confirmation_required', 'view_confirmation_required'];

    public const MENTION_NAMES = 64;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Languages $languages,
        private readonly FormTokens $tokens,
        private readonly PasteDocuments $documents,
        private readonly Metrics $metrics,
        private readonly SocialApi $social,
    ) {}

    public function show(Request $request, string $id): Response|RedirectResponse
    {
        return $this->present($request, $id, null);
    }

    public function showAs(Request $request, string $id, string $view): Response|RedirectResponse
    {
        return $this->present($request, $id, self::routeView($view));
    }

    public function burn(Request $request, string $id): Response|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $view = self::requestedView($request);
        $response = $this->core->post('/pastes/'.$id.'/consume', [
            'unlock_token' => null,
            'grant' => ViewGrants::get($request, $id),
            'as' => $view,
        ], $actor);
        if (! $response->ok()) {
            if ($response->status === 409 && $response->errorCode() === 'not_burn_after_read') {
                return self::redirectTo($id, $view);
            }

            return $this->gate($request, $id, $response, 403, $view);
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }
        $grant = Grant::fromArray(Json::object($response->json, 'grant'));
        if (! Grant::valid($grant->token, CarbonImmutable::now()->getTimestamp())) {
            throw CoreUnavailable::malformed('grant');
        }
        $this->metrics->increment('doxland_web_paste_views_total', ['view' => 'confirmed']);

        return self::redirectTo($id, $view)->withCookie(ViewGrants::cookie($id, $grant->token, (bool) config('session.secure')));
    }

    public function comments(Request $request, string $id, string $cursor): Response|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $meta = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
        if (! $meta->ok()) {
            throw CoreFailure::from($meta);
        }
        $paste = PasteMeta::fromArray(Json::object($meta->json, 'paste'));
        $viewer = Viewer::fromArray(Json::object($meta->json, 'viewer'));
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }
        if ($paste->isEphemeral() || ! $paste->commentsEnabled) {
            return redirect()->route('paste.show', ['id' => $id], 303);
        }

        $comments = $this->commentPage($id, $cursor, $actor);
        if ($paste->encrypted) {
            SecurityHeaders::allowCryptoWorker($request);
        }
        if ($paste->encrypted || $paste->isProtected()) {
            Nav::classify($request, 'protected');
        }
        $envelope = null;
        if ($paste->isV2()) {
            $content = $this->core->get('/pastes/'.$id.'/content', [], $actor);
            $envelope = $content->ok() ? Json::string($content->json, 'content', '/\A[A-Za-z0-9_-]+\z/', 2_097_152) : null;
        }

        return response()->view('paste.comments', [
            'paste' => $paste,
            'viewer' => $viewer,
            'comments' => $comments,
            'next' => $this->commentsNext($id, $comments),
            'commentEnvelopes' => self::commentEnvelopes($paste, $comments),
            'envelope' => $envelope === null ? null : JsonScript::encode($envelope),
            'cryptoWorker' => $paste->encrypted,
            'canReact' => $actor->isUser() && ! $paste->isProtected() && $paste->purpose === null && $paste->status === 'active',
            'mentionNames' => self::mentionNames($paste, $comments),
            'replyTo' => self::replyTo($request),
        ]);
    }

    /** @return array<string, string> */
    public static function readQuery(Request $request, string $id, bool $withGrant): array
    {
        $grant = $withGrant ? ViewGrants::get($request, $id) : null;

        return $grant === null ? [] : ['grant' => $grant];
    }

    /** @return 'text'|'code' */
    public static function routeView(string $view): string
    {
        return match ($view) {
            'text' => 'text',
            'code' => 'code',
            default => throw CoreFailure::notFound(),
        };
    }

    /** @return 'text'|'code'|null */
    public static function requestedView(Request $request): ?string
    {
        return match ($request->request->get('view')) {
            'text' => 'text',
            'code' => 'code',
            default => null,
        };
    }

    /** @param 'text'|'code'|null $view */
    public static function redirectTo(string $id, ?string $view): RedirectResponse
    {
        return $view === null
            ? redirect()->route('paste.show', ['id' => $id], 303)
            : redirect()->route('paste.as', ['id' => $id, 'view' => $view], 303);
    }

    /** @param 'text'|'code'|null $as */
    private function present(Request $request, string $id, ?string $as): Response|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $query = self::readQuery($request, $id, true);
        if ($as !== null) {
            $query['as'] = $as;
        }
        $response = $this->core->getWithin('/pastes/'.$id.'/view', $actor->isUser() ? $query + ['comments' => self::COMMENTS_PER_PAGE] : $query, $actor, PasteDocuments::DECODE_LIMIT);
        if ($actor->isUser() && $response->status === 400) {
            $response = $this->core->getWithin('/pastes/'.$id.'/view', $query, $actor, PasteDocuments::DECODE_LIMIT);
        }
        if (! $response->ok()) {
            return $this->gate($request, $id, $response, 200, $as);
        }
        $raw = null;
        $inline = false;
        if ($response->oversized) {
            if (isset($query['grant'])) {
                throw CoreUnavailable::oversized();
            }
            $fetched = $this->core->get('/pastes/'.$id.'/content', [], $actor);
            if (! $fetched->ok()) {
                return $this->gate($request, $id, $fetched, 200, $as);
            }
            $meta = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
            if (! $meta->ok()) {
                throw CoreFailure::from($meta);
            }
            $paste = PasteMeta::fromArray(Json::object($fetched->json, 'paste'));
            $viewer = Viewer::fromArray(Json::object($meta->json, 'viewer'));
            $raw = Json::string($fetched->json, 'content', null, 2_097_152);
            $social = ['reactions' => null, 'next' => false];
            $photos = PhotoSet::from($meta->json, $paste);
        } else {
            $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
            $viewer = Viewer::fromArray(Json::object($response->json, 'viewer'));
            $social = self::social($response->json, $paste);
            $photos = PhotoSet::from($response->json, $paste);
            $inline = self::inlineComments($response->json, $paste);
        }
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }
        if ($as !== null && ! $paste->encrypted && $as === $paste->display) {
            return redirect()->route('paste.show', ['id' => $id], 301);
        }
        $view = ViewSwitch::shown($paste->display, $paste->encrypted, $as);
        $content = $raw === null ? PasteDocuments::parse($response->json, $paste->encrypted, $view, PasteDocuments::PAGE_LINES, PasteDocuments::PAGE_BYTES) : null;
        if ($content === null) {
            $raw ??= $this->fallbackText($paste, $actor);
            $content = PasteDocuments::fallback($raw, $paste->encrypted, PasteDocuments::PAGE_LINES, PasteDocuments::PAGE_BYTES);
        }

        $comments = $inline === false ? $this->firstComments($paste, $viewer, $actor) : $inline;

        return $this->render($request, $paste, $viewer, $content, $raw, $as, $view, $comments, $actor, $social, $photos);
    }

    /**
     * @param  array<string, mixed>  $json
     * @return Page<Comment>|null|false
     */
    public static function inlineComments(array $json, PasteMeta $paste): Page|null|false
    {
        if (! array_key_exists('comments', $json)) {
            return false;
        }
        $open = $paste->commentsEnabled && ! $paste->isEphemeral();
        if ($json['comments'] === null) {
            return $open ? throw CoreUnavailable::malformed('comments') : null;
        }
        if (! $open) {
            throw CoreUnavailable::malformed('comments');
        }

        return self::checkedComments(Json::object($json, 'comments'), $paste->id);
    }

    /**
     * @param  array<string, mixed>  $json
     * @return array{reactions: Reactions|null, next: bool}
     */
    public static function social(array $json, PasteMeta $paste): array
    {
        $reactions = array_key_exists('reactions', $json) && $json['reactions'] !== null ? Reactions::fromArray(Json::object($json, 'reactions')) : null;
        if ($reactions !== null && ($paste->isProtected() || $paste->purpose !== null)) {
            throw CoreUnavailable::malformed('reactions');
        }

        return [
            'reactions' => $reactions,
            'next' => array_key_exists('next', $json) && Json::bool($json, 'next'),
        ];
    }

    private function fallbackText(PasteMeta $paste, Actor $actor): string
    {
        if ($paste->isEphemeral()) {
            throw CoreUnavailable::malformed('content');
        }
        $response = $this->core->get('/pastes/'.$paste->id.'/content', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        if (PasteMeta::fromArray(Json::object($response->json, 'paste'))->id !== $paste->id) {
            throw CoreUnavailable::malformed('paste');
        }

        return Json::string($response->json, 'content', null, 2_097_152);
    }

    /** @param 'text'|'code'|null $view */
    private function gate(Request $request, string $id, CoreResponse $response, int $status, ?string $view): Response
    {
        $code = $response->errorCode();
        $data = $response->errorPaste();
        $secure = (bool) config('session.secure');
        if ($response->status === 409 && in_array($code, self::CONFIRMATIONS, true) && $data !== null) {
            $paste = PasteMeta::fromArray($data);
            if ($paste->id !== $id) {
                throw CoreUnavailable::malformed('paste');
            }
            $page = response()->view('paste.burn', [
                'paste' => $paste,
                'limited' => $code === 'view_confirmation_required',
                'viewsLeft' => $paste->viewsLeft,
                'requestedView' => $view ?? '',
            ]);

            return ViewGrants::get($request, $id) === null ? $page : $page->withCookie(ViewGrants::forget($id, $secure));
        }
        if ($response->status === 410) {
            $failure = CoreFailure::from($response);
            $appealUrl = $failure->reason === 'removed' ? $this->appealUrl($id, Actor::fromRequest($request)) : null;
            if ($appealUrl !== null) {
                return response()->view('errors.410', ['exception' => $failure, 'appealUrl' => $appealUrl], 410);
            }

            throw $failure;
        }

        throw CoreFailure::from($response);
    }

    private function appealUrl(string $id, Actor $actor): ?string
    {
        if (! $actor->isUser()) {
            return null;
        }
        try {
            $response = $this->core->get('/pastes/'.$id.'/appeal', [], $actor);
        } catch (CoreUnavailable) {
            return null;
        }
        if (! $response->ok()) {
            return null;
        }
        $appealable = $response->json['appealable'] ?? null;

        return $appealable === true || ($response->json['appeal'] ?? null) !== null ? route('paste.appeal', ['id' => $id]) : null;
    }

    /** @return Page<Comment>|null */
    private function firstComments(PasteMeta $paste, Viewer $viewer, Actor $actor): ?Page
    {
        if (! $paste->commentsEnabled || $paste->isEphemeral()) {
            return null;
        }
        if ($paste->commentCount === 0 && ! $viewer->canComment && ! $viewer->isStaff) {
            return new Page([], null);
        }

        return $this->commentPage($paste->id, null, $actor);
    }

    /** @return Page<Comment> */
    private function commentPage(string $id, ?string $cursor, Actor $actor): Page
    {
        $query = ['limit' => self::COMMENTS_PER_PAGE];
        if ($cursor !== null) {
            $query['after'] = $cursor;
        }
        $response = $this->core->get('/pastes/'.$id.'/comments', $query, $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return self::checkedComments($response->json, $id);
    }

    /**
     * @param  array<array-key, mixed>  $json
     * @return Page<Comment>
     */
    private static function checkedComments(array $json, string $id): Page
    {
        Json::exact($json, ['items', 'next'], 'comments');
        $page = Page::fromArray($json, Comment::listFrom(...));
        if (count($page->items) > self::COMMENTS_PER_PAGE) {
            throw CoreUnavailable::malformed('comments');
        }
        foreach ($page->items as $comment) {
            if ($comment->pasteId !== $id) {
                throw CoreUnavailable::malformed('comment');
            }
        }

        return $page;
    }

    /** @param Page<Comment>|null $comments */
    private function commentsNext(string $id, ?Page $comments): ?string
    {
        return $comments?->next !== null
            ? route('paste.comments', ['id' => $id, 'cursor' => $comments->next])
            : null;
    }

    /** @param Page<Comment>|null $comments */
    public static function commentEnvelopes(PasteMeta $paste, ?Page $comments): ?HtmlString
    {
        if (! $paste->isV2() || $comments === null) {
            return null;
        }
        $items = [];
        foreach ($comments->items as $comment) {
            if ($comment->envelope !== null) {
                $items[] = ['id' => $comment->id, 'envelope' => $comment->envelope];
            }
        }

        return JsonScript::encode($items);
    }

    /** @return array{appeal: Appeal|null, appealable: bool} */
    private function appealState(PasteMeta $paste, Viewer $viewer, Actor $actor): array
    {
        if ($paste->status !== 'hidden' || ! $viewer->isOwner || ! $actor->isUser()) {
            return ['appeal' => null, 'appealable' => false];
        }
        try {
            $response = $this->core->get('/pastes/'.$paste->id.'/appeal', [], $actor);
        } catch (CoreUnavailable) {
            return ['appeal' => null, 'appealable' => false];
        }
        if (! $response->ok()) {
            return ['appeal' => null, 'appealable' => false];
        }
        $appeal = $response->json['appeal'] ?? null;
        $parsed = $appeal === null ? null : Appeal::fromArray(Json::asObject($appeal, 'appeal'));

        return [
            'appeal' => $parsed !== null && $parsed->pasteId === $paste->id ? $parsed : null,
            'appealable' => Json::bool($response->json, 'appealable'),
        ];
    }

    /**
     * @param  Page<Comment>|null  $comments
     * @param  'text'|'code'|null  $as
     * @param  'auto'|'text'|'code'  $view
     * @param  array{reactions: Reactions|null, next: bool}  $social
     */
    private function render(Request $request, PasteMeta $paste, Viewer $viewer, ViewContent $content, ?string $raw, ?string $as, string $view, ?Page $comments, Actor $actor, array $social, ?PhotoSet $photos): Response
    {
        $encrypted = $content->mode === 'encrypted';
        $ephemeral = $paste->isEphemeral();
        $commentable = ! $ephemeral && $comments !== null && $viewer->canComment;
        $token = $ephemeral ? ViewGrants::get($request, $paste->id) : null;
        $expiry = $token === null ? null : Grant::expiry($token);
        $grant = $token === null || $expiry === null ? null : new Grant($token, CarbonImmutable::createFromTimestampUTC($expiry), $paste->viewsLeft);
        $vault = $viewer->vault($paste);
        $worker = $encrypted || $photos !== null || $vault !== null || $viewer->crewEntry !== null;
        if ($worker) {
            SecurityHeaders::allowCryptoWorker($request);
        }
        if ($encrypted || $paste->encrypted || $paste->isProtected() || $vault !== null || $viewer->crewEntry !== null || ($photos !== null && $photos->world === PhotoSet::E2E)) {
            Nav::classify($request, 'protected');
        }
        if ($photos !== null && $photos->world === PhotoSet::E2E) {
            SecurityHeaders::allowBlobImages($request);
        }
        $document = $content->document;
        $copyText = match (true) {
            $encrypted => null,
            $document !== null => $this->documents->copyText($document, $paste->sizeBytes, $ephemeral, '/pastes/'.$paste->id.'/content', self::readQuery($request, $paste->id, false), $actor),
            default => $content->truncated ? null : $raw,
        };
        $this->metrics->increment('doxland_web_paste_views_total', ['view' => $view]);

        return response()->view('paste.show', [
            'paste' => $paste,
            'viewer' => $viewer,
            'document' => $document,
            'view' => $view,
            'display' => $paste->display,
            'viewSwitch' => ViewSwitch::links(
                $paste->display,
                $paste->encrypted,
                $as,
                route('paste.show', ['id' => $paste->id]),
                static fn (string $other): string => route('paste.as', ['id' => $paste->id, 'view' => $other]),
            ),
            'codePrefs' => CodePrefs::fromRequest($request),
            'fallback' => $content->mode === 'plain' ? $content : null,
            'canonical' => $as === null ? null : SiteUrl::paste($paste->id),
            'copyText' => $copyText,
            'envelope' => $encrypted && $content->envelope !== null ? JsonScript::encode($content->envelope) : null,
            'syntaxName' => $this->languages->name($paste->syntax, $actor),
            'comments' => $comments,
            'commentsNext' => $this->commentsNext($paste->id, $comments),
            'grant' => $grant,
            'burned' => $ephemeral,
            'grantSeconds' => $expiry === null ? null : max(0, $expiry - CarbonImmutable::now()->getTimestamp()),
            'viewsLeft' => $paste->viewsLeft,
            'commentFormToken' => $commentable ? $this->tokens->issue('comment') : null,
            'commentEnvelopes' => self::commentEnvelopes($paste, $comments),
            'noindex' => $paste->visibility !== 'public' || $paste->hasPassword || $ephemeral || $paste->encrypted,
            'cryptoWorker' => $worker,
            'reactions' => $social['reactions'],
            'canReact' => $social['reactions'] !== null && $actor->isUser() && ! $viewer->isOwner && $paste->status === 'active' && ! $paste->consumed,
            'hasNext' => $paste->discoverable && $social['next'],
            'similar' => $this->similar($paste, $actor),
            'mentionNames' => self::mentionNames($paste, $comments),
            'replyTo' => self::replyTo($request),
            'menu' => PasteMenu::for($paste, $viewer, $view),
            'discoverable' => $paste->discoverable,
            'photos' => $photos?->visible($viewer->isOwner) ?? [],
            'photoSet' => $photos,
            'photosIsland' => $photos?->island(),
            'vault' => $vault === null ? null : JsonScript::encode($vault),
            'canKeep' => $vault !== null && $vault['entry'] === null && ! $ephemeral && $paste->status === 'active',
            'crewLine' => $paste->crew,
            'crewKey' => $viewer->crewEntry === null || $viewer->crewEpoch === null || $viewer->crewId === null || $viewer->crewTag === null || $viewer->e2eRoot === null ? null
                : JsonScript::encode(['tag' => $viewer->crewTag, 'crew' => $viewer->crewId, 'entry' => $viewer->crewEntry, 'epoch' => $viewer->crewEpoch, 'root' => $viewer->e2eRoot, 'paste' => $paste->id]),
            'og' => $paste->discoverable ? [
                'title' => $paste->title === '' ? 'doxland' : $paste->title,
                'description' => Text::get('public.og.paste', ['lines' => $paste->lineCount, 'name' => $paste->ownerName ?? Text::get('public.meta.by_anonymous')]),
                'image' => SiteUrl::to('/og/p/'.$paste->id.'.png'),
            ] : null,
        ] + $this->appealState($paste, $viewer, $actor));
    }

    /** @return list<PasteMeta> */
    private function similar(PasteMeta $paste, Actor $actor): array
    {
        if (! $paste->discoverable) {
            return [];
        }
        try {
            return $this->social->similar($actor, $paste->id);
        } catch (CoreUnavailable|CoreFailure $exception) {
            $this->metrics->degraded('core', 'similar', $exception);

            return [];
        }
    }

    /**
     * @param  Page<Comment>|null  $comments
     * @return list<string>
     */
    public static function mentionNames(PasteMeta $paste, ?Page $comments): array
    {
        if ($paste->encrypted || $paste->isProtected()) {
            return [];
        }
        $names = [];
        if ($paste->ownerName !== null) {
            $names[$paste->ownerName] = $paste->ownerName;
        }
        foreach ($comments->items ?? [] as $comment) {
            if (count($names) >= self::MENTION_NAMES) {
                break;
            }
            $names[$comment->authorName] = $comment->authorName;
        }

        return array_values($names);
    }

    public static function replyTo(Request $request): ?string
    {
        $value = $request->session()->get('reply_to');

        return is_string($value) && preg_match(Json::UUID, $value) === 1 ? $value : null;
    }
}

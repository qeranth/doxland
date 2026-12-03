<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\FormInput;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Diff;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Revision;
use App\Core\Data\Viewer;
use App\Core\Languages;
use App\Core\PasteDocuments;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\CodePrefs;
use App\Support\Metrics;
use App\Support\Nav\Nav;
use App\Support\SiteUrl;
use App\Support\ViewSwitch;
use App\View\JsonScript;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class RevisionController extends Controller
{
    public const REVISION = '(100|[1-9][0-9]?)';

    public const FORKS_PER_PAGE = 50;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Languages $languages,
        private readonly PasteDocuments $documents,
        private readonly Metrics $metrics,
    ) {}

    public function history(Request $request, string $id): Response
    {
        $actor = Actor::fromRequest($request);
        $response = $this->core->get('/pastes/'.$id.'/revisions', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $paste = self::paste($response, $id);
        $revisions = Revision::listFrom(Json::list($response->json, 'items'), $id);
        if ($revisions === [] || ! $revisions[0]->current || $revisions[0]->revision !== $paste->revision) {
            throw CoreUnavailable::malformed('items');
        }

        return response()->view('paste.history', [
            'paste' => $paste,
            'viewer' => Viewer::fromArray(Json::object($response->json, 'viewer')),
            'revisions' => $revisions,
            'noindex' => true,
        ]);
    }

    public function show(Request $request, string $id, string $n): Response|RedirectResponse
    {
        return $this->present($request, $id, self::number($n), null);
    }

    public function showAs(Request $request, string $id, string $n, string $view): Response|RedirectResponse
    {
        return $this->present($request, $id, self::number($n), PasteViewController::routeView($view));
    }

    public function remove(Request $request, string $id, string $n): RedirectResponse
    {
        $revision = self::number($n);
        if (! FormInput::confirmed($request)) {
            return $this->back($request, $id, 'error', Text::get('public.history.remove_confirm_required'));
        }
        $response = $this->core->post('/pastes/'.$id.'/revisions/'.$revision.'/remove', [], Actor::fromRequest($request));
        if ($response->status === 200) {
            $removed = Revision::fromArray(Json::object($response->json, 'revision'));
            if ($removed->pasteId !== $id || $removed->revision !== $revision || ! $removed->isRemoved()) {
                throw CoreUnavailable::malformed('revision');
            }

            return $this->back($request, $id, 'ok', Text::get('public.history.removed', ['revision' => $revision]));
        }
        if ($response->status === 409) {
            return $this->back($request, $id, 'error', Text::get('public.history.remove_refused'));
        }
        if ($response->status === 429) {
            return $this->back($request, $id, 'error', Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)]));
        }

        throw CoreFailure::from($response);
    }

    public function diff(Request $request, string $id, string $a, string $b): Response|RedirectResponse
    {
        $from = self::number($a);
        $to = self::number($b);
        if ($from === $to) {
            throw CoreFailure::notFound();
        }
        if ($from > $to) {
            return redirect()->route('paste.diff', ['id' => $id, 'a' => $to, 'b' => $from], 301);
        }
        $actor = Actor::fromRequest($request);
        $response = $this->core->get('/pastes/'.$id.'/diff/'.$from.'/'.$to, [], $actor);
        if ($response->ok()) {
            $paste = self::paste($response, $id);

            return response()->view('paste.diff', [
                'paste' => $paste,
                'viewer' => $this->viewer($id, $actor),
                'diff' => Diff::fromArray(Json::object($response->json, 'diff'), $from, $to),
                'from' => $from,
                'to' => $to,
                'envelopeA' => null,
                'envelopeB' => null,
                'diffWasm' => null,
                'noindex' => true,
                'cryptoWorker' => false,
            ]);
        }
        if (! ($response->status === 409 && $response->errorCode() === 'not_diffable')) {
            return $this->refused($response, $id);
        }
        $first = $this->revisionContent($id, $from, $actor);
        if ($first instanceof RedirectResponse) {
            return $first;
        }
        $second = $this->revisionContent($id, $to, $actor);
        if ($second instanceof RedirectResponse) {
            return $second;
        }
        [$paste, , $envelopeA] = $first;
        $envelopeB = $second[2];
        if (! $paste->encrypted) {
            throw CoreFailure::conflict('not_diffable');
        }
        SecurityHeaders::allowCryptoWorker($request);
        Nav::classify($request, 'protected');

        return response()->view('paste.diff', [
            'paste' => $paste,
            'viewer' => $this->viewer($id, $actor),
            'diff' => null,
            'from' => $from,
            'to' => $to,
            'envelopeA' => JsonScript::encode($envelopeA),
            'envelopeB' => JsonScript::encode($envelopeB),
            'diffWasm' => null,
            'noindex' => true,
            'cryptoWorker' => true,
        ]);
    }

    public function forks(Request $request, string $id, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        $meta = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
        if (! $meta->ok()) {
            throw CoreFailure::from($meta);
        }
        $paste = self::paste($meta, $id);
        $viewer = Viewer::fromArray(Json::object($meta->json, 'viewer'));
        $query = ['limit' => self::FORKS_PER_PAGE];
        if ($cursor !== null) {
            $query['after'] = $cursor;
        }
        $response = $this->core->get('/pastes/'.$id.'/forks', $query, $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $page = Page::fromArray($response->json, PasteMeta::listFrom(...));
        if (count($page->items) > self::FORKS_PER_PAGE) {
            throw CoreUnavailable::malformed('items');
        }

        return response()->view('paste.forks', [
            'paste' => $paste,
            'viewer' => $viewer,
            'page' => $page,
            'forks' => $page->items,
            'isFirst' => $cursor === null,
            'next' => $page->next !== null ? route('paste.forks.after', ['id' => $id, 'cursor' => $page->next]) : null,
            'noindex' => $paste->visibility !== 'public' || $paste->hasPassword,
        ]);
    }

    /** @param 'text'|'code'|null $as */
    private function present(Request $request, string $id, int $revision, ?string $as): Response|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $path = '/pastes/'.$id.'/revisions/'.$revision;
        $response = $this->core->getWithin($path.'/view', $as === null ? [] : ['as' => $as], $actor, PasteDocuments::DECODE_LIMIT);
        if (! $response->ok()) {
            return $this->refused($response, $id);
        }
        $raw = null;
        if ($response->oversized) {
            $fetched = $this->revisionContent($id, $revision, $actor);
            if ($fetched instanceof RedirectResponse) {
                return $fetched;
            }
            [$paste, $meta, $raw] = $fetched;
            $viewer = $this->viewer($id, $actor);
        } else {
            $paste = self::paste($response, $id);
            $meta = Revision::fromArray(Json::object($response->json, 'revision'));
            $viewer = Viewer::fromArray(Json::object($response->json, 'viewer'));
        }
        if ($meta->pasteId !== $id || $meta->revision !== $revision || $meta->isRemoved()) {
            throw CoreUnavailable::malformed('revision');
        }
        if ($meta->current) {
            return $as === null || (! $paste->encrypted && $as === $paste->display)
                ? redirect()->route('paste.show', ['id' => $id], 301)
                : redirect()->route('paste.as', ['id' => $id, 'view' => $as], 301);
        }
        if ($as !== null && ! $paste->encrypted && $as === $meta->display) {
            return redirect()->route('paste.revision', ['id' => $id, 'n' => $revision], 301);
        }
        $view = ViewSwitch::shown($meta->display, $paste->encrypted, $as);
        $content = $raw === null ? PasteDocuments::parse($response->json, $paste->encrypted, $view, PasteDocuments::PAGE_LINES, PasteDocuments::PAGE_BYTES) : null;
        if ($content === null) {
            if ($raw === null) {
                $fetched = $this->revisionContent($id, $revision, $actor);
                if ($fetched instanceof RedirectResponse) {
                    return $fetched;
                }
                $raw = $fetched[2];
            }
            $content = PasteDocuments::fallback($raw, $paste->encrypted, PasteDocuments::PAGE_LINES, PasteDocuments::PAGE_BYTES);
        }
        $encrypted = $content->mode === 'encrypted';
        if ($encrypted) {
            SecurityHeaders::allowCryptoWorker($request);
        }
        if ($encrypted || $paste->encrypted || $paste->isProtected()) {
            Nav::classify($request, 'protected');
        }
        $document = $content->document;
        $this->metrics->increment('doxland_web_paste_views_total', ['view' => $view]);

        return response()->view('paste.revision', [
            'paste' => $paste,
            'viewer' => $viewer,
            'revision' => $meta,
            'document' => $document,
            'view' => $view,
            'display' => $meta->display,
            'viewSwitch' => ViewSwitch::links(
                $meta->display,
                $paste->encrypted,
                $as,
                route('paste.revision', ['id' => $id, 'n' => $revision]),
                static fn (string $other): string => route('paste.revision.as', ['id' => $id, 'n' => $revision, 'view' => $other]),
            ),
            'codePrefs' => CodePrefs::fromRequest($request),
            'fallback' => $content->mode === 'plain' ? $content : null,
            'canonical' => $as === null ? null : SiteUrl::to('/p/'.$id.'/rev/'.$revision),
            'copyText' => match (true) {
                $encrypted => null,
                $document !== null => $this->documents->copyText($document, $meta->sizeBytes, false, $path.'/content', [], $actor),
                default => $content->truncated ? null : $raw,
            },
            'envelope' => $encrypted && $content->envelope !== null ? JsonScript::encode($content->envelope) : null,
            'syntaxName' => $this->languages->name($meta->syntax, $actor),
            'total' => $paste->revision,
            'noindex' => true,
            'cryptoWorker' => $encrypted,
        ]);
    }

    public static function number(string $value): int
    {
        if (preg_match('/\A'.self::REVISION.'\z/', $value) !== 1) {
            throw CoreFailure::notFound();
        }

        return (int) $value;
    }

    public static function paste(CoreResponse $response, string $id): PasteMeta
    {
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        if ($paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }

        return $paste;
    }

    private function viewer(string $id, Actor $actor): Viewer
    {
        $meta = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
        if (! $meta->ok()) {
            throw CoreFailure::from($meta);
        }
        self::paste($meta, $id);

        return Viewer::fromArray(Json::object($meta->json, 'viewer'));
    }

    /** @return array{0: PasteMeta, 1: Revision, 2: string}|RedirectResponse */
    private function revisionContent(string $id, int $revision, Actor $actor): array|RedirectResponse
    {
        $response = $this->core->get('/pastes/'.$id.'/revisions/'.$revision.'/content', [], $actor);
        if (! $response->ok()) {
            return $this->refused($response, $id);
        }
        $paste = self::paste($response, $id);
        $meta = Revision::fromArray(Json::object($response->json, 'revision'));
        if ($meta->revision !== $revision || $meta->pasteId !== $id) {
            throw CoreUnavailable::malformed('revision');
        }

        return [$paste, $meta, Json::string($response->json, 'content', null, 2_097_152)];
    }

    private function refused(CoreResponse $response, string $id): RedirectResponse
    {
        $code = $response->errorCode();
        if ($response->status === 409 && in_array($code, PasteViewController::CONFIRMATIONS, true)) {
            return redirect()->route('paste.show', ['id' => $id], 303);
        }

        throw CoreFailure::from($response);
    }

    private function back(Request $request, string $id, string $type, string $text): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => $type, 'text' => $text]);

        return redirect()->route('paste.history', ['id' => $id], 303);
    }
}

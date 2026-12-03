<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\ViewContent;
use App\Core\Languages;
use App\Core\PasteDocuments;
use App\Http\Controllers\Controller;
use App\Support\CodePrefs;
use App\Support\Metrics;
use App\Support\SiteUrl;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class EmbedController extends Controller
{
    public const MAX_LINES = 1000;

    public const MAX_BYTES = 262_144;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Languages $languages,
        private readonly Metrics $metrics,
    ) {}

    public function __invoke(Request $request, string $id): Response
    {
        $ip = $request->ip();
        if (! is_string($ip)) {
            return $this->error(404, null);
        }
        $actor = Actor::anonymous($ip);
        try {
            $response = $this->core->getWithin('/pastes/'.$id.'/embed', [], $actor, PasteDocuments::DECODE_LIMIT);
        } catch (CoreUnavailable $exception) {
            return $this->error(503, $exception->retryAfter);
        }
        if ($response->oversized) {
            return $this->error(503, CoreUnavailable::DEFAULT_RETRY_AFTER);
        }
        if (! $response->ok()) {
            return match ($response->status) {
                410 => $this->error(410, null),
                429 => $this->error(429, max(1, $response->retryAfter() ?? 60)),
                409, 404, 403 => $this->error(404, null),
                default => $this->error(503, CoreUnavailable::DEFAULT_RETRY_AFTER),
            };
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        if ($paste->id !== $id || ! $paste->isEmbeddable()) {
            return $this->error(404, null);
        }
        $content = PasteDocuments::parse($response->json, false, $paste->display, self::MAX_LINES, self::MAX_BYTES)
            ?? $this->fallback($id, $actor);
        if ($content === null) {
            return $this->error(503, CoreUnavailable::DEFAULT_RETRY_AFTER);
        }
        try {
            $syntaxName = $this->languages->name($paste->syntax, $actor);
        } catch (CoreUnavailable) {
            $syntaxName = $paste->syntax;
        }
        $document = $content->document;
        $this->metrics->increment('doxland_web_embed_total', ['status' => '200']);

        return response()->view('paste.embed', [
            'paste' => $paste,
            'document' => $document,
            'view' => $paste->display,
            'display' => $paste->display,
            'viewSwitch' => [],
            'codePrefs' => CodePrefs::defaults(),
            'fallback' => $document === null ? $content : null,
            'syntaxName' => $syntaxName,
            'url' => SiteUrl::paste($paste->id),
            'truncated' => $content->truncated,
            'shownLines' => $document === null ? count($content->lines) : $document->shownLines,
        ], 200, [
            'Cache-Control' => ($paste->visibility === 'public' ? 'public' : 'private').', max-age=60',
            'X-Robots-Tag' => 'noindex',
        ]);
    }

    private function fallback(string $id, Actor $actor): ?ViewContent
    {
        try {
            $fetched = $this->core->get('/pastes/'.$id.'/content', [], $actor);
            if (! $fetched->ok() || PasteMeta::fromArray(Json::object($fetched->json, 'paste'))->id !== $id) {
                return null;
            }

            return PasteDocuments::fallback(Json::string($fetched->json, 'content', null, 2_097_152), false, self::MAX_LINES, self::MAX_BYTES);
        } catch (CoreUnavailable) {
            return null;
        }
    }

    private function error(int $status, ?int $retryAfter): Response
    {
        $this->metrics->increment('doxland_web_embed_total', ['status' => (string) $status]);
        $headers = ['Cache-Control' => 'no-store, private', 'X-Robots-Tag' => 'noindex'];
        if ($retryAfter !== null) {
            $headers['Retry-After'] = (string) max(1, min(3600, $retryAfter));
        }

        return response()->view('embed.error', ['status' => $status], $status, $headers);
    }
}

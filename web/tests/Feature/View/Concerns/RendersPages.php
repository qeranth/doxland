<?php

declare(strict_types=1);

namespace Tests\Feature\View\Concerns;

use App\Core\Data\Comment;
use App\Core\Data\Intel\Document;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Reactions;
use App\Core\Data\Viewer;
use App\Models\User;
use App\Support\CodePrefs;
use App\Support\ViewSwitch;
use Carbon\CarbonImmutable;
use DOMDocument;
use DOMElement;
use DOMNode;
use DOMXPath;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Illuminate\Session\ArraySessionHandler;
use Illuminate\Session\Store;
use Illuminate\Support\HtmlString;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\Public\Concerns\FakesCore;

trait RendersPages
{
    use FakesCore;

    public const NOW = '2026-11-04T12:00:00Z';

    public const ID = 'Ab3dE5gH9jK1';

    public const OWNER = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    protected function setUpRendersPages(): void
    {
        CarbonImmutable::setTestNow(CarbonImmutable::parse(self::NOW));
    }

    protected function tearDownRendersPages(): void
    {
        CarbonImmutable::setTestNow();
    }

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     * @param  array<string, string>  $cookies
     * @param  array<string, string>  $attributes
     */
    protected function page(string $path, string $view, array $data, ?User $user = null, array $cookies = [], bool $session = true, string $locale = 'en', array $attributes = []): string
    {
        $request = Request::create($path, 'GET', [], $cookies, [], ['REMOTE_ADDR' => '203.0.113.7', 'HTTP_HOST' => '127.0.0.1']);
        foreach ($attributes as $attribute => $value) {
            $request->attributes->set($attribute, $value);
        }
        if ($session) {
            $store = new Store('doxland_session', new ArraySessionHandler(120));
            $store->start();
            $request->setLaravelSession($store);
        }
        $this->app->instance('request', $request);
        $route = $this->app['router']->getRoutes()->match($request);
        $request->setRouteResolver(static fn (): Route => $route);
        if ($user !== null) {
            $this->app['auth']->guard()->setUser($user);
            $request->setUserResolver(static fn (): User => $user);
        }
        $this->app->setLocale($locale);
        $this->app['view']->share('errors', new ViewErrorBag);

        return view($view, $data)->render();
    }

    /** @param array<string, mixed> $overrides */
    protected static function meta(array $overrides = []): PasteMeta
    {
        return PasteMeta::fromArray(array_merge(self::paste([
            'title' => 'grocery list',
            'syntax' => 'text',
            'owner_id' => null,
            'owner_name' => null,
            'line_count' => 4,
            'size_bytes' => 31,
            'views' => 41,
            'comment_count' => 2,
            'created_at' => '2026-11-04T10:00:00Z',
            'display' => 'auto',
            'kind' => 'text',
            'lang' => 'en',
            'dir' => 'ltr',
            'discoverable' => true,
            'reactions' => ['plus' => 3, 'heart' => 2],
        ]), $overrides));
    }

    /** @param array<string, bool> $overrides */
    protected static function viewerOf(array $overrides = []): Viewer
    {
        return Viewer::fromArray(self::viewer($overrides));
    }

    /** @param list<string> $lines */
    protected static function plainDocument(array $lines, string $kind = 'text', int $readingSeconds = 1): Document
    {
        $text = implode("\n", $lines);
        $words = str_word_count($text);

        return Document::fromArray([
            'v' => 1, 'engine' => 1, 'view' => 'auto', 'kind' => $kind, 'confidence' => 90, 'lang' => 'en', 'lang_confidence' => 90,
            'script' => 'Latn', 'dir' => 'ltr', 'code_lang' => $kind === 'code' ? 'python' : 'text',
            'stats' => ['bytes' => mb_strlen($text, '8bit'), 'chars' => mb_strlen($text), 'words' => $words, 'lines' => count($lines), 'cjk_chars' => 0,
                'reading_seconds' => max($readingSeconds, intdiv(60 * $words + 499, 500))],
            'observations' => ['bom' => false, 'line_endings' => 'lf', 'final_newline' => true, 'tabs' => 0, 'trailing_spaces' => 0, 'invisible' => 0,
                'invisible_line' => null, 'bidi' => 0, 'bidi_line' => null, 'controls' => 0, 'controls_line' => null],
            'blocks' => [['type' => 'paragraph', 'from' => 1, 'to' => count($lines), 'dir' => 'ltr', 'lang' => 'en', 'reflow' => false, 'joins' => [],
                'lines' => array_map(static fn (string $line): array => [['t', $line]], $lines)]],
            'shown' => ['lines' => count($lines), 'bytes' => mb_strlen($text, '8bit')], 'truncated' => false, 'degraded' => null,
        ], 10_000, 1_048_576);
    }

    /** @param array<string, mixed> $overrides */
    protected static function threadComment(array $overrides = []): Comment
    {
        return Comment::fromArray(array_merge(self::comment([
            'author_name' => 'mert_codes',
            'author_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c',
            'body' => 'remember the olive oil',
            'created_at' => '2026-11-04T11:00:00Z',
            'parent_id' => null,
            'root_id' => null,
            'depth' => 0,
            'mentions' => [],
            'reactions' => ['counts' => [], 'mine' => []],
            'blocked' => false,
        ]), $overrides));
    }

    /**
     * @param  array<string, mixed>  $extra
     * @return array<string, mixed>
     */
    protected static function pasteData(PasteMeta $paste, Viewer $viewer, ?Document $document, array $extra = []): array
    {
        return array_merge([
            'paste' => $paste,
            'viewer' => $viewer,
            'document' => $document,
            'view' => 'auto',
            'display' => $paste->display,
            'viewSwitch' => ViewSwitch::links($paste->display, $paste->encrypted, null, route('paste.show', ['id' => $paste->id]), static fn (string $view): string => route('paste.as', ['id' => $paste->id, 'view' => $view])),
            'codePrefs' => CodePrefs::defaults(),
            'fallback' => null,
            'canonical' => null,
            'copyText' => $paste->encrypted ? null : "eggs\nbread\n",
            'envelope' => $paste->encrypted ? new HtmlString('"envelope"') : null,
            'syntaxName' => 'Plain text',
            'comments' => new Page([], null),
            'commentsNext' => null,
            'grant' => null,
            'burned' => false,
            'grantSeconds' => null,
            'viewsLeft' => $paste->viewsLeft,
            'commentFormToken' => null,
            'commentEnvelopes' => null,
            'noindex' => false,
            'cryptoWorker' => $paste->encrypted,
            'appeal' => null,
            'appealable' => false,
            'reactions' => $paste->encrypted ? null : Reactions::fromArray(['counts' => $paste->reactions, 'mine' => []]),
            'canReact' => false,
            'hasNext' => true,
            'similar' => [],
            'mentionNames' => [],
            'replyTo' => null,
            'discoverable' => $paste->discoverable,
            'og' => null,
        ], $extra);
    }

    protected static function xpath(string $html): DOMXPath
    {
        $dom = new DOMDocument;
        $dom->loadHTML('<?xml encoding="utf-8"?>'.$html, LIBXML_NOERROR | LIBXML_NONET);

        return new DOMXPath($dom);
    }

    protected static function nodes(string $html, string $query): int
    {
        $nodes = self::xpath($html)->query($query);

        return $nodes === false ? 0 : $nodes->length;
    }

    /** @return list<string> */
    protected static function labels(string $html, string $query): array
    {
        $out = [];
        $nodes = self::xpath($html)->query($query);
        foreach ($nodes === false ? [] : $nodes as $node) {
            if (! $node instanceof DOMNode) {
                continue;
            }
            $doc = new DOMDocument;
            $doc->appendChild($doc->importNode($node, true));
            $hidden = (new DOMXPath($doc))->query('//*[(@aria-hidden="true" and not(contains(concat(" ", @class, " "), " bk ")) and not(contains(concat(" ", @class, " "), " caret "))) or contains(concat(" ", @class, " "), " phone-only ") or contains(concat(" ", @class, " "), " sr-only ")]');
            foreach ($hidden === false ? [] : iterator_to_array($hidden) as $drop) {
                if ($drop instanceof DOMElement) {
                    $drop->parentNode?->removeChild($drop);
                }
            }
            $out[] = trim((string) preg_replace('/\s+/u', ' ', $doc->textContent));
        }

        return $out;
    }

    /** @return list<string> */
    protected static function texts(string $html, string $query): array
    {
        $out = [];
        $nodes = self::xpath($html)->query($query);
        foreach ($nodes === false ? [] : $nodes as $node) {
            if ($node instanceof DOMNode) {
                $out[] = trim((string) preg_replace('/\s+/u', ' ', $node->textContent));
            }
        }

        return $out;
    }

    protected static function between(string $html, string $start, string $end): string
    {
        $from = mb_strpos($html, $start);
        $to = $from === false ? false : mb_strpos($html, $end, $from);

        return $from === false || $to === false ? '' : mb_substr($html, $from, $to - $from);
    }
}

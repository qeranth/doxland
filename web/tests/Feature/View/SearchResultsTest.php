<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\Text;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class SearchResultsTest extends TestCase
{
    use FakesCore;

    public function test_snippets_render_escaped_segments_with_marks_inside_an_isolate(): void
    {
        $this->core('GET /search', Http::response(['query' => 'needle', 'mode' => 'fts', 'items' => [
            self::paste(['id' => 'Snp000000001', 'snippet' => [['t', '…<script>alert(1)</script> & '], ['m', 'needle'], ['t', ' "tail"…']], 'match' => 'fts']),
            self::paste(['id' => 'Snp000000002', 'title' => 'needle in title', 'snippet' => null, 'match' => 'fts']),
        ], 'next' => null]));
        $html = (string) $this->get('/search/needle')->assertOk()->getContent();
        $this->assertStringContainsString('<p class="snip" dir="auto"><bdi>…&lt;script&gt;alert(1)&lt;/script&gt; &amp; <mark>needle</mark> &quot;tail&quot;…</bdi></p>', $html);
        $this->assertMatchesRegularExpression('#<ol class="plist"\s+aria-label="results"\s*>#', $html);
        $this->assertStringContainsString('<bdi>needle in title</bdi></a>', $html);
        $this->assertStringContainsString('data-peek="Snp000000002"', $html);
        $this->assertStringNotContainsString('<script>alert', $html);
        $this->assertSame(1, mb_substr_count($html, '<mark>'));
        $this->assertSame(1, mb_substr_count($html, 'class="snip"'));
        $this->assertStringNotContainsString(Text::get('public.search.fuzzy'), $html);
    }

    public function test_snippet_segments_lose_bidi_and_invisible_characters(): void
    {
        $this->core('GET /search', Http::response(['query' => 'needle', 'mode' => 'fts', 'items' => [
            self::paste(['snippet' => [['t', "a\u{202E}b\u{200B}c\u{2066}d "], ['m', 'needle']], 'match' => 'fts']),
        ], 'next' => null]));
        $html = (string) $this->get('/search/needle')->assertOk()->getContent();
        $this->assertStringContainsString("<bdi>a\u{FFFD}b\u{FFFD}c\u{FFFD}d <mark>needle</mark></bdi>", $html);
        foreach (["\u{202E}", "\u{200B}", "\u{2066}"] as $unsafe) {
            $this->assertStringNotContainsString($unsafe, $html);
        }
    }

    public function test_fuzzy_pages_say_the_titles_only_look_similar(): void
    {
        $this->core('GET /search', Http::response(['query' => 'quiksort', 'mode' => 'fuzzy', 'items' => [
            self::paste(['title' => 'haskell quicksort', 'snippet' => null, 'match' => 'fuzzy']),
        ], 'next' => null]));
        $html = (string) $this->get('/search/quiksort')->assertOk()->getContent();
        $this->assertStringContainsString('<p class="meta">'.e(Text::get('public.search.fuzzy')).'</p>', $html);
        $this->assertStringContainsString('<bdi>haskell quicksort</bdi>', $html);
    }

    public function test_an_empty_fuzzy_page_shows_only_the_empty_state(): void
    {
        $this->core('GET /search', Http::response(['query' => 'zzzz', 'mode' => 'fuzzy', 'items' => [], 'next' => null]));
        $html = (string) $this->get('/search/zzzz')->assertOk()->getContent();
        $this->assertStringNotContainsString(e(Text::get('public.search.fuzzy')), $html);
        $this->assertStringContainsString('<div class="empty-box">', $html);
        $this->assertStringContainsString('<p>nothing found for &quot;zzzz&quot;. try fewer or other words.</p>', $html);
        $this->assertStringContainsString('<p><a href="http://127.0.0.1/browse">[&nbsp;browse&nbsp;]</a></p>', $html);
        $this->assertStringNotContainsString('<thead', $html);
    }

    public function test_right_to_left_pages_keep_snippets_isolated(): void
    {
        $this->core('GET /search', Http::response(['query' => 'needle', 'mode' => 'fts', 'items' => [
            self::paste(['snippet' => [['t', 'see '], ['m', 'needle']], 'match' => 'fts']),
        ], 'next' => null]));
        $html = (string) $this->withUnencryptedCookie('doxland_locale', 'ar')->get('/search/needle')->assertOk()->getContent();
        $this->assertStringContainsString('<html lang="ar" dir="rtl"', $html);
        $this->assertStringContainsString('<p class="snip" dir="auto"><bdi>see <mark>needle</mark></bdi></p>', $html);
    }
}

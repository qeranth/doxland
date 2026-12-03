<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\PasteMeta;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\View\Concerns\RendersDocuments;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class PasteDocumentPagesTest extends TestCase
{
    use RendersDocuments;
    use RendersPages;

    /** @return array<string, mixed> */
    private static function fixture(string $name): array
    {
        $data = json_decode((string) file_get_contents(self::fixturePath($name.'.json')), true, 512, JSON_THROW_ON_ERROR);
        self::assertIsArray($data);
        $out = [];
        foreach ($data as $key => $value) {
            $out[(string) $key] = $value;
        }

        return $out;
    }

    /**
     * @param  array<string, mixed>  $document
     * @param  array<string, mixed>  $paste
     * @param  array<string, mixed>|null  $code
     */
    private function serve(array $document, array $paste = [], ?array $code = null): void
    {
        $stats = $document['stats'];
        $this->assertIsArray($stats);
        $meta = self::paste($paste + [
            'syntax' => $document['code_lang'],
            'display' => 'auto',
            'kind' => $document['kind'],
            'lang' => $document['lang'],
            'dir' => $document['dir'],
            'syntax_detected' => $document['code_lang'] !== 'text',
            'line_count' => $stats['lines'],
            'size_bytes' => $stats['bytes'],
        ]);
        $this->core('GET /pastes/'.self::ID.'/view', static function (Request $request) use ($meta, $document, $code) {
            parse_str((string) parse_url($request->url(), PHP_URL_QUERY), $query);
            $served = ($query['as'] ?? null) === 'code' && $code !== null ? $code : $document;

            return Http::response(['paste' => $meta, 'viewer' => self::viewer(), 'content' => self::documentContent($served)]);
        });
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
    }

    public function test_a_plain_text_paste_reads_as_text_with_its_header_and_no_gutter(): void
    {
        $this->serve(self::fixture('paragraphs'), ['title' => 'garden notes']);
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();

        $this->assertSame(['garden notes'], self::texts($html, '//h2[@id="paste-title"]/bdi'));
        $this->assertSame(['alice_01', '4 days ago', '7 lines'], self::texts($html, '//p[contains(@class, "paste-meta")]/span[@class="seg"]/bdi'));
        $this->assertSame(['type', 'text', 'language of the text', 'english', 'size', '0.3 KB', 'lines', '7', 'words', '54'], array_slice(self::texts($html, '//details[@id="about"]/dl/*'), 0, 10));
        $this->assertSame(1, self::nodes($html, '//dl[@class="about"]/dd/bdi[@lang="en"]'));
        $this->assertStringContainsString('<div class="doc" id="doc" data-view="auto" data-kind="text" dir="ltr" data-user-content>', $html);
        $this->assertStringContainsString('<p class="b-p" dir="ltr" lang="en">', $html);
        $this->assertStringNotContainsString('paste-code', $html);
        $this->assertStringNotContainsString('class="ln"', $html);
        $this->assertStringNotContainsString('data-code-prefs', $html);
        $this->assertSame(0, self::nodes($html, '//a[contains(@href, "/as/")]'));
        $this->assertStringNotContainsString('rel="canonical"', $html);
        $this->assertStringNotContainsString('noindex', $html);
        $this->assertStringContainsString('<a href="https://xn--bcher-kva.example/liste" rel="nofollow ugc noopener noreferrer">https://xn--bcher-kva.example/liste</a>', $html);
        $this->assertStringContainsString('<textarea id="paste-text" class="copy-source" hidden readonly', $html);
        $this->assertSame(1, self::nodes($html, '//button[@data-copy="#paste-text" and not(@hidden) and contains(@class, "js-only")]'));
    }

    public function test_the_code_view_is_a_separate_noindexed_page_with_a_gutter_and_preferences(): void
    {
        $this->serve(self::fixture('paragraphs'), [], self::codeDocument("line one\nline two\n", 'text'));
        $html = (string) $this->withUnencryptedCookie('doxland_code', 'w1n0')->get('/p/'.self::ID.'/as/code')->assertOk()->getContent();

        $this->assertStringContainsString('<meta name="robots" content="noindex, follow">', $html);
        $this->assertStringContainsString('<link rel="canonical" href="http://127.0.0.1/p/'.self::ID.'">', $html);
        $this->assertStringContainsString('<div class="doc doc-code" id="doc" data-view="code" data-kind="code" dir="ltr" data-wrap="1" data-numbers="0" data-user-content>', $html);
        $this->assertStringContainsString('<tr id="L1"><td class="ln"><a href="#L1">1</a></td><td class="lc">line one</td></tr>', $html);
        $this->assertSame(['show as text'], self::texts($html, '//ul[@class="menu-list"]/li/a[@href="http://127.0.0.1/p/'.self::ID.'"]'));
        $wrap = '//form[@data-code-prefs="wrap" and @action="http://127.0.0.1/prefs/code"]';
        $this->assertSame(['0', '0', '/p/'.self::ID.'/as/code'], self::texts($html, $wrap.'/input[@name="wrap" or @name="numbers" or @name="return_to"]/@value'));
        $this->assertSame(['wrap long lines'], self::texts($html, $wrap.'/button[@aria-pressed="true"]'));
        $numbers = '//form[@data-code-prefs="numbers"]';
        $this->assertSame(['1', '1', '/p/'.self::ID.'/as/code'], self::texts($html, $numbers.'/input[@name="wrap" or @name="numbers" or @name="return_to"]/@value'));
        $this->assertSame(['show line numbers'], self::texts($html, $numbers.'/button[@aria-pressed="false"]'));
        $this->assertSame(['plain text'], self::texts($html, '//dl[@class="about"]/dt[text()="type"]/following-sibling::dd[1]'));
        $this->assertSame(0, self::nodes($html, '//button[@data-copy="#paste-text"]'));
    }

    public function test_the_header_warns_about_bidi_controls_and_links_the_first_line(): void
    {
        $this->serve(self::fixture('markers'));
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();

        $this->assertMatchesRegularExpression('#<p class="meta paste-meta obs"><bdi><span class="obs-bidi"><a href="\#L1">\d+ bidi controls</a>: these can reorder how the text reads</span></bdi> · <bdi><a href="\#L1">\d+ invisible characters</a></bdi> · <bdi><a href="\#L1">\d+ control characters?</a></bdi></p>#', $html);
        $this->assertStringContainsString('<span class="t-cc">[U+202E]</span>', $html);
        $this->assertStringNotContainsString("\u{202E}", $html);
        $this->assertStringContainsString('&lt;b&gt;&amp;amp; &quot;quoted&quot; &#039;single&#039; [U+202E] &lt;/b&gt;', str_replace('&apos;', '&#039;', $html));
    }

    public function test_simplified_and_shortened_documents_say_so(): void
    {
        $this->serve(self::fixture('degraded'));
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();

        $this->assertSame([
            '[*] only the first 7 of 9 lines are shown here. use [ raw text ] or [ download ] for all of it.',
            '[*] parts of this paste are shown simplified. [ show as code ] and the raw text show every line exactly.',
        ], self::texts($html, '//main//p[contains(@class, "notice-info")]'));
        $this->assertSame(3, self::nodes($html, '//main//p[contains(@class, "notice-info")]/span[@class="nowrap"]'));
        $this->assertStringNotContainsString('id="paste-text"', $html);
        $this->assertStringNotContainsString('data-copy="#paste-text"', $html);
    }

    public function test_a_document_built_without_the_engine_keeps_the_stored_kind_and_language(): void
    {
        $document = self::textDocument("fn main() {}\n", ['kind' => 'text', 'confidence' => 0, 'lang' => 'und', 'lang_confidence' => 0, 'degraded' => 'plain']);
        $this->serve($document, ['syntax' => 'rust', 'kind' => 'code', 'lang' => 'und', 'syntax_detected' => true]);
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();

        $this->assertSame(['Rust (found automatically)'], self::texts($html, '//dl[@class="about"]/dt[text()="type"]/following-sibling::dd[1]'));
        $this->assertStringContainsString('parts of this paste are shown simplified.', $html);
        $this->assertSame(0, self::nodes($html, '//dl[@class="about"]/dt[text()="words" or text()="language of the text"]'));
    }

    public function test_mixed_pastes_label_each_block_and_offer_a_copy_per_block(): void
    {
        $this->serve(self::fixture('mixed'));
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();

        $this->assertSame(['text and code'], self::texts($html, '//dl[@class="about"]/dt[text()="type"]/following-sibling::dd[1]'));
        $this->assertSame(4, mb_substr_count($html, 'class="linkish b-copy"'));
        $this->assertSame(['Python', 'conf', 'sql', 'log'], self::texts($html, '//span[@class="b-label"]'));
        $this->assertStringContainsString('<span class="lg-lv lv-error">ERROR</span>', $html);
    }

    public function test_an_earlier_revision_reads_as_text_with_its_own_switch_and_the_paste_canonical(): void
    {
        $document = self::fixture('markdown');
        $stats = $document['stats'];
        $this->assertIsArray($stats);
        $paste = self::paste(['syntax' => 'markdown', 'display' => 'auto', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr', 'revision' => 2, 'updated_at' => '2026-11-01T10:00:00Z', 'revision_changes' => ['content']]);
        $revision = self::revision(['syntax' => 'markdown', 'display' => 'auto', 'size_bytes' => $stats['bytes'], 'line_count' => $stats['lines']]);
        $this->core('GET /pastes/'.self::ID.'/revisions/1/view', Http::response(['paste' => $paste, 'viewer' => self::viewer(), 'revision' => $revision, 'content' => self::documentContent($document)]));
        $html = (string) $this->get('/p/'.self::ID.'/rev/1')->assertOk()->getContent();

        $this->assertStringContainsString('<div class="doc" id="doc" data-view="auto" data-kind="markdown" dir="ltr" data-user-content>', $html);
        $this->assertStringContainsString('<h3 class="b-h" data-level="1" dir="ltr" id="L1">Release notes</h3>', $html);
        $this->assertSame(['[ show as code ]'], self::texts($html, '//div[contains(@class, "paste-actions")]/a[@href="http://127.0.0.1/p/'.self::ID.'/rev/1/as/code"]'));
        $this->assertSame(1, self::nodes($html, '//p[contains(@class, "notice-info")]/a[@href="http://127.0.0.1/p/'.self::ID.'" and @data-keep-fragment]'));
        $this->assertStringNotContainsString('rel="canonical"', $html);
        $this->assertStringContainsString('<meta name="robots" content="noindex, nofollow">', $html);
    }

    public function test_the_interstitial_carries_the_requested_view_only_when_it_is_known(): void
    {
        foreach (['code' => 'code', 'text' => 'text', '' => '', 'x" onfocus="y' => ''] as $requested => $kept) {
            $html = view('paste.burn', ['limited' => false, 'viewsLeft' => null, 'paste' => PasteMeta::fromArray(self::paste(['has_password' => true, 'burn_after_read' => true])), 'requestedView' => $requested, 'errors' => new ViewErrorBag])->render();
            $this->assertStringContainsString('<input type="hidden" name="view" value="'.$kept.'">', $html, $requested);
            $this->assertStringNotContainsString('onfocus', $html);
        }
    }

    public function test_right_to_left_text_reads_right_to_left_on_every_interface_language(): void
    {
        foreach (['en', 'ar', 'ja', 'tr'] as $locale) {
            $this->serve(self::fixture('rtl-cjk'));
            $html = (string) $this->withUnencryptedCookie('doxland_locale', $locale)->get('/p/'.self::ID)->assertOk()->getContent();
            $this->assertStringContainsString('<div class="doc" id="doc" data-view="auto" data-kind="text" dir="rtl" data-user-content>', $html, $locale);
            $this->assertStringContainsString('<p class="b-p" dir="ltr" lang="ja">', $html, $locale);
            $this->assertSame(['العربية'], self::texts($html, '//dl[@class="about"]/dd/bdi[@lang="ar"]'), $locale);
        }
    }
}

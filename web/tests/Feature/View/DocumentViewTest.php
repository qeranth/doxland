<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Block;
use App\Core\Data\Intel\CodeBlock;
use App\Core\Data\Intel\DataBlock;
use App\Core\Data\Intel\DataError;
use App\Core\Data\Intel\DataTable;
use App\Core\Data\Intel\Document;
use App\Core\Data\Intel\Kind;
use App\Core\Data\Intel\Observations;
use App\Core\Data\Intel\OutlineEntry;
use App\Core\Data\Intel\ParagraphBlock;
use App\Core\Data\Intel\PreBlock;
use App\Core\Data\Intel\Stats;
use App\Core\Data\ViewContent;
use App\View\DocumentView;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\Feature\View\Concerns\RendersDocuments;
use Tests\TestCase;

final class DocumentViewTest extends TestCase
{
    use RendersDocuments;

    private const MARKER_RANGES = [
        [0x0001, 0x0008], [0x000B, 0x000C], [0x000D, 0x000D], [0x000E, 0x001F], [0x007F, 0x009F],
        [0x061C, 0x061C], [0x200E, 0x200F], [0x202A, 0x202E], [0x2066, 0x2069],
        [0x00AD, 0x00AD], [0x034F, 0x034F], [0x115F, 0x1160], [0x17B4, 0x17B5], [0x180B, 0x180F], [0x200B, 0x200D],
        [0x2028, 0x2029], [0x2060, 0x2064], [0x206A, 0x206F], [0x3164, 0x3164], [0xFE00, 0xFE0F], [0xFEFF, 0xFEFF],
        [0xFFA0, 0xFFA0], [0xFFF9, 0xFFFB], [0x1D173, 0x1D17A], [0xE0000, 0xE007F], [0xE0100, 0xE01EF],
    ];

    private const PROSE_KEPT = [0x200C, 0x200D, 0xFE0E, 0xFE0F];

    private const BLOCK_TYPES = ['paragraph', 'pre', 'code', 'data', 'log', 'diff', 'heading', 'list', 'quote', 'rule'];

    /** @return iterable<string, array{string}> */
    public static function fixtures(): iterable
    {
        foreach (glob(self::fixturePath('*.json')) ?: [] as $file) {
            if (! str_ends_with($file, '.tree.json')) {
                yield basename($file, '.json') => [basename($file, '.json')];
            }
        }
    }

    #[DataProvider('fixtures')]
    public function test_every_fixture_renders_the_shared_element_tree(string $name): void
    {
        $expected = json_decode((string) file_get_contents(self::fixturePath($name.'.tree.json')), false, 512, JSON_THROW_ON_ERROR);
        $html = (string) self::renderer()->render(self::fixtureDocument($name));

        $this->assertEquals($expected, json_decode((string) json_encode(self::tree($html)), false, 512, JSON_THROW_ON_ERROR));
    }

    public function test_the_fixtures_cover_every_block_type_span_form_and_view(): void
    {
        $types = [];
        $forms = [];
        $views = [];
        foreach (self::fixtures() as [$name]) {
            $json = json_decode((string) file_get_contents(self::fixturePath($name.'.json')), true, 512, JSON_THROW_ON_ERROR);
            $this->assertIsArray($json);
            $this->assertIsString($json['view']);
            $views[] = $json['view'];
            array_walk_recursive($json, static function (mixed $value, int|string $key) use (&$types): void {
                if ($key === 'type' && is_string($value)) {
                    $types[$value] = true;
                }
            });
            preg_match_all('/\["(t|l|x|i|b|bi|c|ts|lv|[a-z]{2})",/', (string) file_get_contents(self::fixturePath($name.'.json')), $matches);
            foreach ($matches[1] as $form) {
                $forms[$form] = true;
            }
        }
        $this->assertEqualsCanonicalizing(self::BLOCK_TYPES, array_keys($types));
        foreach (['t', 'l', 'x', 'i', 'b', 'bi', 'c', 'ts', 'lv', 'tx', 'kw', 'fn', 'st'] as $form) {
            $this->assertArrayHasKey($form, $forms, 'no fixture uses the span form '.$form);
        }
        $this->assertEqualsCanonicalizing(['auto', 'text', 'code'], array_values(array_unique($views)));
    }

    public function test_every_marker_character_is_shown_in_every_family_except_the_prose_joiners(): void
    {
        foreach (self::MARKER_RANGES as [$first, $last]) {
            for ($code = $first; $code <= $last; $code++) {
                $char = mb_chr($code, 'UTF-8');
                $this->assertIsString($char);
                $label = '<span class="t-cc">[U+'.sprintf('%04X', $code).']</span>';
                $this->assertSame('a'.$label.'b', DocumentView::marked('a'.$char.'b', false), sprintf('U+%04X', $code));
                $prose = DocumentView::marked('a'.$char.'b', true);
                if (in_array($code, self::PROSE_KEPT, true)) {
                    $this->assertSame('a'.$char.'b', $prose);
                } else {
                    $this->assertSame('a'.$label.'b', $prose, sprintf('U+%04X in prose', $code));
                }
            }
        }
        $this->assertSame('a&lt;b&gt;&amp;&quot;&apos;[U+202E]', DocumentView::marked('a<b>&"\'[U+202E]', false));
        $this->assertSame("tab\tkept", DocumentView::marked("tab\tkept", false));
        $this->assertSame("x\u{FFFD}y", DocumentView::marked("x\xFFy", false));
    }

    public function test_model_strings_are_escaped_everywhere_and_never_become_markup(): void
    {
        $hostile = '"><script>alert(1)</script><img src=x onerror=alert(1)>';
        $document = $this->document('auto', Kind::Mixed, [
            new ParagraphBlock(1, 1, 'ltr', 'en', false, [], [[['t', $hostile], ['l', 'https://example.org/a', 'https://example.org/a?x="><b>', $hostile]]]),
            new CodeBlock(2, 2, 'python', 90, 'fence', $hostile, true, [], [[['kw', $hostile]]]),
            new CodeBlock(3, 3, 'text', 90, 'fence', $hostile, false, [], [[['tx', 'x']]]),
            new DataBlock(4, 5, 'csv', false, new DataError(5, 2, 'field_count'), false, [], new DataTable(',', true, 2, 1, [$hostile, 'b'], [[$hostile, '&amp;']], false)),
            new PreBlock(6, 6, 'indent', 'ltr', [[['t', $hostile]]]),
        ], 6);
        $html = (string) (new DocumentView(static fn (string $id): string => $hostile, false, true, '/p/x/as/code"><b>'))->render($document);

        $this->assertStringNotContainsString('<script', $html);
        $this->assertStringNotContainsString('<img', $html);
        $this->assertStringNotContainsString('"><b>', $html);
        $this->assertStringContainsString('&lt;script&gt;alert(1)&lt;/script&gt;', $html);
        $this->assertStringContainsString('<th scope="col">&quot;&gt;&lt;script&gt;', $html);
        $this->assertStringContainsString('<td>&amp;amp;</td>', $html);
        $this->assertStringContainsString('<span class="b-label">&quot;&gt;&lt;script&gt;', $html);
        $this->assertStringContainsString('href="/p/x/as/code&quot;&gt;&lt;b&gt;"', $html);
        $tree = self::tree($html);
        $this->assertSame('div', $tree[0]);
        $this->assertStringNotContainsString('"script"', (string) json_encode($tree));
    }

    public function test_links_carry_the_rel_set_and_no_target_and_failing_hrefs_render_as_text(): void
    {
        $safe = ['l', 'https://example.org/x', 'https://example.org/x', 'https://example.org/x'];
        $document = $this->document('auto', Kind::Text, [
            new ParagraphBlock(1, 1, 'ltr', null, false, [], [[$safe]]),
            new ParagraphBlock(2, 2, 'ltr', null, false, [], [[['l', 'javascript:alert(1)', 'javascript:alert(1)', 'click']]]),
            new ParagraphBlock(3, 3, 'ltr', null, false, [], [[['l', 'https://a.example/x', 'https://a.example/"onmouseover=x', 'shown']]]),
            new ParagraphBlock(4, 4, 'ltr', null, false, [], [[['l', 'https://b.example/', 'https://b.example/'.str_repeat('a', 2100), 'long']]]),
        ], 4);
        $html = (string) self::renderer()->render($document);

        $this->assertSame(1, mb_substr_count($html, '<a '));
        $this->assertStringContainsString('<a href="https://example.org/x" rel="nofollow ugc noopener noreferrer">https://example.org/x</a>', $html);
        $this->assertStringNotContainsString('target=', $html);
        $this->assertStringContainsString('<span class="ln-t" id="L2">javascript:alert(1)</span>', $html);
        $this->assertStringContainsString('<span class="ln-t" id="L3">https://a.example/x</span>', $html);
        $this->assertStringNotContainsString('click', $html);
        foreach (['javascript:x', 'data:text/html,x', 'https://', 'https://exa mple.org', 'https://example.org/<x>', "https://example.org/a'b", 'https://example.org/a\\b', 'https://example.org/`x', 'ftp://example.org/'] as $href) {
            $this->assertFalse(DocumentView::safeHref($href), $href);
        }
        foreach (['https://example.org', 'http://xn--bcher-kva.example:8080/p?q=1#f', 'https://example.org/%7Ex(1)'] as $href) {
            $this->assertTrue(DocumentView::safeHref($href), $href);
        }
    }

    public function test_paragraphs_carry_their_own_direction_and_language(): void
    {
        $html = (string) self::renderer()->render(self::fixtureDocument('rtl-cjk'));

        $this->assertStringContainsString('<div class="doc" id="doc" data-view="auto" data-kind="text" dir="rtl" data-user-content>', $html);
        $this->assertStringContainsString('<p class="b-p" dir="rtl" lang="ar">', $html);
        $this->assertStringContainsString('<p class="b-p" dir="rtl" lang="fa">', $html);
        $this->assertStringContainsString('<p class="b-p" dir="ltr" lang="ja">', $html);
        $this->assertStringContainsString('<p class="b-p" dir="ltr" lang="zh-CN">', $html);
        $this->assertStringContainsString('<div class="b-pre" data-role="indent" dir="rtl" data-scroll-box tabindex="0" role="region" aria-label="scrolls sideways" data-cue="&lt;- scroll -&gt;">', $html);
        $this->assertStringContainsString('<div class="b-pre" data-role="art" dir="ltr" data-scroll-box tabindex="0" role="region" aria-label="scrolls sideways" data-cue="&lt;- scroll -&gt;">', $html);
        $this->assertStringContainsString("می\u{200C}خواهم", $html);
        $this->assertStringContainsString('<p class="b-p" dir="ltr"><span class="ln-t" id="L4">', (string) self::renderer()->render(self::fixtureDocument('degraded')));
    }

    public function test_only_the_code_view_has_a_gutter_and_it_follows_the_preferences(): void
    {
        foreach (self::fixtures() as [$name]) {
            $document = self::fixtureDocument($name);
            $html = (string) self::renderer()->render($document);
            if ($document->view === 'code') {
                $this->assertStringContainsString('<table class="paste-code" id="paste-code">', $html);
                $this->assertStringContainsString('<td class="ln"><a href="#L1">1</a></td>', $html);
            } else {
                $this->assertStringNotContainsString('paste-code', $html, $name);
                $this->assertStringNotContainsString('class="ln"', $html, $name);
                $this->assertStringNotContainsString('data-numbers', $html, $name);
            }
        }
        $code = self::fixtureDocument('code-view');
        $this->assertStringContainsString('class="doc doc-code" id="doc" data-view="code" data-kind="code" dir="ltr" data-wrap="1" data-numbers="0" data-user-content>', (string) self::renderer(true, false)->render($code));
        $this->assertStringContainsString('data-wrap="0" data-numbers="1" data-user-content>', (string) self::renderer()->render($code));
    }

    public function test_the_code_view_shows_an_outline_only_from_three_entries(): void
    {
        $two = $this->document('code', Kind::Code, [new CodeBlock(1, 2, 'python', 90, 'whole', null, false, [new OutlineEntry('function', 'a<b', 1), new OutlineEntry('class', 'B', 2)], [[['tx', 'x']], []])], 2);
        $this->assertStringNotContainsString('class="outline"', (string) self::renderer()->render($two));

        $html = (string) self::renderer()->render(self::fixtureDocument('code-view'));
        $this->assertStringContainsString('<p class="outline"><span class="meta">outline:</span> <a href="#L3">load</a> · <a href="#L6">Store</a> · <a href="#L9">main</a></p>', $html);
    }

    public function test_data_blocks_report_validity_and_mark_the_error_line(): void
    {
        $html = (string) self::renderer()->render(self::fixtureDocument('data-yaml-invalid'));
        $this->assertStringContainsString('<span class="b-meta"> · 4 lines · <a href="#L3">error at line 3, column 1: tab in the indentation</a></span>', $html);
        $this->assertStringContainsString('<span class="ln-t err" id="L3">', $html);
        $this->assertSame(1, mb_substr_count($html, ' err"'));

        $csv = (string) self::renderer(codeUrl: null)->render(self::fixtureDocument('csv'));
        $this->assertStringContainsString('<table class="data-preview sticky">', $csv);
        $this->assertStringContainsString('<p class="b-more meta">showing 3 of 5 rows</p>', $csv);
    }

    public function test_the_plain_fallback_splits_paragraphs_and_keeps_the_markers(): void
    {
        $content = new ViewContent('plain', [[['tx', 'first line']], [['tx', "second\u{202E}line"]], [['tx', '  ']], [['tx', 'مرحبا world']], [['tx', '<x>']]], false, null);

        $text = (string) self::renderer()->plain($content, 'auto', 'text');
        $this->assertSame('<div class="doc" id="doc" data-view="auto" data-kind="text" dir="ltr" data-user-content>'
            .'<p class="b-p" dir="ltr"><span class="ln-t" id="L1">first line</span><br><span class="ln-t" id="L2">second<span class="t-cc">[U+202E]</span>line</span></p>'
            .'<p class="b-p" dir="rtl"><span class="ln-t" id="L4">مرحبا world</span><br><span class="ln-t" id="L5">&lt;x&gt;</span></p></div>', $text);

        $code = (string) self::renderer(true, true)->plain($content, 'code', 'code');
        $this->assertStringStartsWith('<div class="doc doc-code" id="doc" data-view="code" data-kind="code" dir="ltr" data-wrap="1" data-numbers="1" data-user-content><div class="code-box" dir="ltr" data-scroll-box tabindex="0" role="region" aria-label="scrolls sideways" data-cue="&lt;- scroll -&gt;"><table class="paste-code" id="paste-code"><tbody><tr id="L1">', $code);
        $this->assertStringContainsString('<tr id="L3"><td class="ln"><a href="#L3">3</a></td><td class="lc">  </td></tr>', $code);
        $this->assertSame(5, mb_substr_count($code, '<td class="ln">'));
    }

    public function test_the_shared_fixtures_pass_the_strict_document_validation(): void
    {
        foreach (self::fixtures() as [$name]) {
            $this->assertInstanceOf(Document::class, self::fixtureDocument($name));
        }
        $this->expectException(CoreUnavailable::class);
        Document::fromArray(['v' => 1], 10_000, 1_048_576);
    }

    /** @param list<Block> $blocks */
    private function document(string $view, Kind $kind, array $blocks, int $lines): Document
    {
        return new Document(
            1, 1, $view, $kind, 90, 'en', 90, 'Latn', 'ltr', 'text',
            new Stats(100, 100, 10, $lines, 0, 3),
            new Observations(false, 'lf', true, 0, 0, 0, null, 0, null, 0, null),
            $blocks, $lines, 100, false, null,
        );
    }
}

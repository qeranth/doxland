<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\CoreUnavailable;
use App\Core\Data\Intel\CodeBlock;
use App\Core\Data\Intel\DataBlock;
use App\Core\Data\Intel\DiffBlock;
use App\Core\Data\Intel\Document;
use App\Core\Data\Intel\HeadingBlock;
use App\Core\Data\Intel\Kind;
use App\Core\Data\Intel\Limits;
use App\Core\Data\Intel\Link;
use App\Core\Data\Intel\ListBlock;
use App\Core\Data\Intel\LogBlock;
use App\Core\Data\Intel\Markers;
use App\Core\Data\Intel\ParagraphBlock;
use App\Core\Data\Intel\PreBlock;
use App\Core\Data\Intel\QuoteBlock;
use App\Core\Data\Intel\RuleBlock;
use App\Core\Data\Intel\Vocabulary;
use App\Core\Data\ViewContent;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;
use Tests\Support\BuildsDocuments;

final class IntelDocumentTest extends TestCase
{
    use BuildsDocuments;

    private const DROP = "\0drop";

    private const MIXED = [
        'the importer stops at row two, see https://example.org/issues/12',
        "said \u{0627}\u{200D}\u{0628} and\u{202E}",
        '',
        '```python',
        'def load(path):',
        '    return open(path)',
        '```',
        '',
        '2026-11-02T09:14:01Z INFO  import started',
        '2026-11-02T09:14:03Z ERROR row 2: bad quote',
        '    at load (x.py:2)',
        '',
        '{"a": [1, 2]}',
        '',
        'a,b',
        '1,2',
        '',
        '--- a/x',
        '+++ b/x',
        '@@ -1 +1 @@',
        '-old',
        '+new',
        '',
        '  /\\_/\\',
        ' ( o.o )',
    ];

    /** @return array<array-key, mixed> */
    private static function mixed(): array
    {
        $text = implode("\n", self::MIXED)."\n";
        $paragraph = static fn (int $from, array $lines, string $dir = 'ltr'): array => [
            'type' => 'paragraph', 'from' => $from, 'to' => $from + count($lines) - 1, 'dir' => $dir, 'lang' => 'en', 'reflow' => false, 'joins' => [], 'lines' => $lines,
        ];
        $base = self::patched(self::patched(self::patched(self::textDocument($text), 'kind', 'mixed'), 'code_lang', 'python'), 'observations', [
            'bom' => false, 'line_endings' => 'lf', 'final_newline' => true, 'tabs' => 0, 'trailing_spaces' => 0,
            'invisible' => 0, 'invisible_line' => null, 'bidi' => 1, 'bidi_line' => 2, 'controls' => 0, 'controls_line' => null,
        ]);

        return self::patched($base, 'blocks', [
            $paragraph(1, [
                [['t', 'the importer stops at row two, see '], ['l', 'https://example.org/issues/12', 'https://example.org/issues/12', 'https://example.org/issues/12']],
                [['t', "said \u{0627}\u{200D}\u{0628} and"], ['x', '202E']],
            ]),
            [
                'type' => 'code', 'from' => 5, 'to' => 6, 'lang' => 'python', 'confidence' => 97, 'source' => 'fence', 'fence' => 'python',
                'highlighted' => true, 'outline' => [['kind' => 'function', 'name' => 'load', 'line' => 5]],
                'lines' => [[['kw', 'def'], ['tx', ' '], ['fn', 'load'], ['pu', '(path):']], [['tx', '    '], ['kw', 'return'], ['tx', ' open(path)']]],
            ],
            [
                'type' => 'log', 'from' => 9, 'to' => 11,
                'levels' => ['trace' => 0, 'debug' => 0, 'info' => 1, 'notice' => 0, 'warn' => 0, 'error' => 1, 'fatal' => 0],
                'lines' => [
                    [['ts', '2026-11-02T09:14:01Z'], ['t', ' '], ['lv', 'INFO', 'info'], ['t', '  import started']],
                    [['ts', '2026-11-02T09:14:03Z'], ['t', ' '], ['lv', 'ERROR', 'error'], ['t', ' row 2: bad quote']],
                    [['t', '    at load (x.py:2)']],
                ],
            ],
            [
                'type' => 'data', 'from' => 13, 'to' => 13, 'format' => 'json', 'valid' => true, 'error' => null, 'highlighted' => true,
                'lines' => [[['pu', '{'], ['st', '"a"'], ['pu', ': ['], ['nu', '1'], ['pu', ', '], ['nu', '2'], ['pu', ']}']]], 'table' => null,
            ],
            [
                'type' => 'data', 'from' => 15, 'to' => 16, 'format' => 'csv', 'valid' => true, 'error' => null, 'highlighted' => false, 'lines' => [],
                'table' => ['delimiter' => ',', 'header' => true, 'columns' => 2, 'rows' => 1, 'head' => ['a', 'b'], 'body' => [['1', '2']], 'truncated' => false],
            ],
            [
                'type' => 'diff', 'from' => 18, 'to' => 22, 'files' => 1, 'hunks' => 1, 'added' => 1, 'removed' => 1, 'valid' => true,
                'ops' => ['meta', 'meta', 'hunk', 'del', 'add'],
                'lines' => [[['t', '--- a/x']], [['t', '+++ b/x']], [['t', '@@ -1 +1 @@']], [['t', '-old']], [['t', '+new']]],
            ],
            ['type' => 'pre', 'from' => 24, 'to' => 25, 'role' => 'art', 'dir' => 'ltr', 'lines' => [[['t', '  /\\_/\\']], [['t', ' ( o.o )']]]],
        ]);
    }

    /** @return array<array-key, mixed> */
    private static function markdown(): array
    {
        $text = "# Guide\n\n1. first *step*\n2. [x] done\n\n> quoted **text**\n\n---\n";

        return self::patched(self::patched(self::textDocument($text), 'kind', 'markdown'), 'blocks', [
            ['type' => 'heading', 'from' => 1, 'to' => 1, 'level' => 1, 'dir' => 'ltr', 'lang' => null, 'spans' => [['t', 'Guide']]],
            ['type' => 'list', 'from' => 3, 'to' => 4, 'ordered' => true, 'start' => 1, 'items' => [
                ['from' => 3, 'to' => 3, 'depth' => 0, 'task' => null, 'dir' => 'ltr', 'lines' => [[['t', 'first '], ['i', 'step']]]],
                ['from' => 4, 'to' => 4, 'depth' => 0, 'task' => true, 'dir' => 'ltr', 'lines' => [[['t', 'done']]]],
            ]],
            ['type' => 'quote', 'from' => 6, 'to' => 6, 'depth' => 1, 'dir' => 'ltr', 'lang' => 'en', 'lines' => [[['t', 'quoted '], ['b', 'text']]]],
            ['type' => 'rule', 'from' => 8, 'to' => 8],
        ]);
    }

    /** @return array<array-key, mixed> */
    private static function base(string $name): array
    {
        return match ($name) {
            'mixed' => self::mixed(),
            'markdown' => self::markdown(),
            'code' => self::codeDocument("x = 1\ny = 2\n", 'python', null, ['blocks' => [[
                'type' => 'code', 'from' => 1, 'to' => 2, 'lang' => 'python', 'confidence' => 100, 'source' => 'whole', 'fence' => null,
                'highlighted' => true, 'outline' => [], 'lines' => [[['va', 'x'], ['tx', ' = 1']], [['va', 'y'], ['tx', ' = 2']]],
            ]]]),
            default => self::textDocument("one\ntwo\n\nthree\n", ['view' => 'text']),
        };
    }

    /** @param array<array-key, mixed> $data */
    private static function parse(array $data, int $maxLines = Limits::SHOWN_LINES_MAX, int $maxBytes = Limits::SHOWN_BYTES_MAX): Document
    {
        return Document::fromArray($data, $maxLines, $maxBytes);
    }

    public function test_a_mixed_document_parses_into_typed_blocks(): void
    {
        $document = self::parse(self::mixed());
        $this->assertSame(Kind::Mixed, $document->kind);
        $this->assertSame('python', $document->codeLang);
        $this->assertSame(25, $document->shownLines);
        $this->assertSame(1, $document->observations->bidi);
        $this->assertSame(2, $document->observations->bidiLine);
        $classes = array_map(static fn (object $block): string => $block::class, $document->blocks);
        $this->assertSame([ParagraphBlock::class, CodeBlock::class, LogBlock::class, DataBlock::class, DataBlock::class, DiffBlock::class, PreBlock::class], $classes);
        $paragraph = $document->blocks[0];
        $this->assertInstanceOf(ParagraphBlock::class, $paragraph);
        $this->assertSame([1, 2], [$paragraph->from(), $paragraph->to()]);
        $this->assertSame(['l', 'https://example.org/issues/12', 'https://example.org/issues/12', 'https://example.org/issues/12'], $paragraph->lines[0][1]);
        $this->assertSame(['x', '202E'], $paragraph->lines[1][1]);
        $code = $document->blocks[1];
        $this->assertInstanceOf(CodeBlock::class, $code);
        $this->assertSame('python', $code->fence);
        $this->assertSame('load', $code->outline[0]->name);
        $csv = $document->blocks[4];
        $this->assertInstanceOf(DataBlock::class, $csv);
        $this->assertSame(['a', 'b'], $csv->table?->head);
        $log = $document->blocks[2];
        $this->assertInstanceOf(LogBlock::class, $log);
        $this->assertSame(1, $log->levels['error']);
        $this->assertNull($document->text());
    }

    public function test_a_markdown_document_parses_its_markdown_blocks(): void
    {
        $document = self::parse(self::markdown());
        $this->assertInstanceOf(HeadingBlock::class, $document->blocks[0]);
        $list = $document->blocks[1];
        $this->assertInstanceOf(ListBlock::class, $list);
        $this->assertTrue($list->items[1]->task);
        $this->assertSame(['i', 'step'], $list->items[0]->lines[0][1]);
        $this->assertInstanceOf(QuoteBlock::class, $document->blocks[2]);
        $this->assertInstanceOf(RuleBlock::class, $document->blocks[3]);
        $this->assertNull($document->text());
    }

    /** @return iterable<string, array{string, string, mixed}> */
    public static function hostile(): iterable
    {
        yield 'unknown top-level member' => ['mixed', 'html', '<b>'];
        yield 'missing member' => ['mixed', 'degraded', self::DROP];
        yield 'schema 2' => ['mixed', 'v', 2];
        yield 'engine 0' => ['mixed', 'engine', 0];
        yield 'engine too large' => ['mixed', 'engine', 65536];
        yield 'engine as string' => ['mixed', 'engine', '1'];
        yield 'engine as float' => ['mixed', 'engine', 1.5];
        yield 'unknown view' => ['mixed', 'view', 'html'];
        yield 'unknown kind' => ['mixed', 'kind', 'profile'];
        yield 'confidence over 100' => ['mixed', 'confidence', 101];
        yield 'unknown language' => ['mixed', 'lang', 'xx'];
        yield 'unsure language not und' => ['mixed', 'lang_confidence', 49];
        yield 'unknown script' => ['mixed', 'script', 'Abcd'];
        yield 'direction auto' => ['mixed', 'dir', 'auto'];
        yield 'unknown code language' => ['mixed', 'code_lang', 'cobol'];
        yield 'unknown degradation' => ['mixed', 'degraded', 'html'];
        yield 'truncated without a cut' => ['mixed', 'truncated', true];
        yield 'shown beyond the content' => ['mixed', 'shown.lines', 26];
        yield 'shown bytes beyond the content' => ['mixed', 'shown.bytes', 100000];
        yield 'shown extra member' => ['mixed', 'shown.extra', 1];
        yield 'chars beyond bytes' => ['mixed', 'stats.chars', 100000];
        yield 'words beyond chars' => ['mixed', 'stats.words', 100000];
        yield 'lines beyond bytes' => ['mixed', 'stats.lines', 100000];
        yield 'cjk beyond words' => ['mixed', 'stats.cjk_chars', 99999];
        yield 'reading time too long' => ['mixed', 'stats.reading_seconds', 100000];
        yield 'reading time too short' => ['mixed', 'stats.reading_seconds', 0];
        yield 'stats extra member' => ['mixed', 'stats.extra', 0];
        yield 'bytes beyond the content limit' => ['mixed', 'stats.bytes', Limits::CONTENT_BYTES_MAX + 1];
        yield 'marker count without its line' => ['mixed', 'observations.bidi_line', null];
        yield 'marker line beyond the content' => ['mixed', 'observations.bidi_line', 26];
        yield 'marker line without a count' => ['mixed', 'observations.controls_line', 3];
        yield 'single line with a final newline' => ['mixed', 'observations.line_endings', 'none'];
        yield 'unknown line endings' => ['mixed', 'observations.line_endings', 'cr'];
        yield 'blocks not a list' => ['mixed', 'blocks', ['a' => 1]];
        yield 'unknown block type' => ['mixed', 'blocks.0.type', 'script'];
        yield 'block extra member' => ['mixed', 'blocks.0.onclick', 'x'];
        yield 'block from zero' => ['mixed', 'blocks.0.from', 0];
        yield 'block beyond the shown lines' => ['mixed', 'blocks.6.to', 26];
        yield 'overlapping blocks' => ['mixed', 'blocks.1.from', 2];
        yield 'line count mismatch' => ['mixed', 'blocks.0.to', 3];
        yield 'unknown span form' => ['mixed', 'blocks.0.lines.0.0.0', 'h'];
        yield 'empty span text' => ['mixed', 'blocks.0.lines.0.0.1', ''];
        yield 'newline in span text' => ['mixed', 'blocks.0.lines.0.0.1', "a\nb"];
        yield 'bidi control in prose text' => ['mixed', 'blocks.0.lines.0.0.1', "a\u{202E}b"];
        yield 'zero width space in prose text' => ['mixed', 'blocks.0.lines.0.0.1', "a\u{200B}b"];
        yield 'nul in text' => ['mixed', 'blocks.0.lines.0.0.1', "a\0b"];
        yield 'carriage return in text' => ['mixed', 'blocks.0.lines.0.0.1', "a\rb"];
        yield 'joiner in code text' => ['mixed', 'blocks.1.lines.0.1.1', "\u{200D}"];
        yield 'joiner in art text' => ['mixed', 'blocks.6.lines.0.0.1', "a\u{200D}b"];
        yield 'tag character in log text' => ['mixed', 'blocks.2.lines.2.0.1', "x\u{E0041}"];
        yield 'span text not a string' => ['mixed', 'blocks.0.lines.0.0.1', 5];
        yield 'span with an extra member' => ['mixed', 'blocks.0.lines.0.0', ['t', 'a', 'b']];
        yield 'span as an object' => ['mixed', 'blocks.0.lines.0.0', ['form' => 't', 'text' => 'a']];
        yield 'line as an object' => ['mixed', 'blocks.0.lines.0', ['a' => ['t', 'x']]];
        yield 'lowercase marker hex' => ['mixed', 'blocks.0.lines.1.1.1', '202e'];
        yield 'marker hex outside the set' => ['mixed', 'blocks.0.lines.1.1.1', '0041'];
        yield 'non-canonical marker hex' => ['mixed', 'blocks.0.lines.1.1.1', '00202E'];
        yield 'surrogate marker hex' => ['mixed', 'blocks.0.lines.1.1.1', 'D800'];
        yield 'nul marker hex' => ['mixed', 'blocks.0.lines.1.1.1', '0000'];
        yield 'link with three members' => ['mixed', 'blocks.0.lines.0.1', ['l', 'https://example.org', 'https://example.org']];
        yield 'link source with a marker' => ['mixed', 'blocks.0.lines.0.1.1', "https://exa\u{200B}mple.org"];
        yield 'link display with a bidi control' => ['mixed', 'blocks.0.lines.0.1.3', "https://\u{202E}gro.elpmaxe"];
        yield 'link inside code' => ['mixed', 'blocks.1.lines.0.0', ['l', 'https://example.org', 'https://example.org', 'https://example.org']];
        yield 'link inside a diff' => ['mixed', 'blocks.5.lines.0.0', ['l', 'https://example.org', 'https://example.org', 'https://example.org']];
        yield 'emphasis outside markdown' => ['mixed', 'blocks.0.lines.0.0.0', 'i'];
        yield 'unknown code class' => ['mixed', 'blocks.1.lines.0.0.0', 'zz'];
        yield 'unknown log level' => ['mixed', 'blocks.2.lines.0.2.2', 'panic'];
        yield 'level span without its level' => ['mixed', 'blocks.2.lines.0.2', ['lv', 'INFO']];
        yield 'timestamp span in a diff' => ['mixed', 'blocks.5.lines.0.0.0', 'ts'];
        yield 'paragraph language und' => ['mixed', 'blocks.0.lang', 'und'];
        yield 'paragraph joins without reflow' => ['mixed', 'blocks.0.joins', [' ']];
        yield 'reflow with missing joins' => ['mixed', 'blocks.0.reflow', true];
        yield 'art written right to left' => ['mixed', 'blocks.6.dir', 'rtl'];
        yield 'unknown pre role' => ['mixed', 'blocks.6.role', 'banner'];
        yield 'whole code block in the auto view' => ['mixed', 'blocks.1.source', 'whole'];
        yield 'fence string on a detected block' => ['mixed', 'blocks.1.source', 'detect'];
        yield 'fence string too long' => ['mixed', 'blocks.1.fence', str_repeat('p', 33)];
        yield 'fence string with a marker' => ['mixed', 'blocks.1.fence', "py\u{202E}"];
        yield 'code language outside the list' => ['mixed', 'blocks.1.lang', 'brainfuck'];
        yield 'outline line outside the block' => ['mixed', 'blocks.1.outline.0.line', 9];
        yield 'outline name too long' => ['mixed', 'blocks.1.outline.0.name', str_repeat('n', 65)];
        yield 'outline name with a marker' => ['mixed', 'blocks.1.outline.0.name', "lo\u{200B}ad"];
        yield 'outline kind outside the list' => ['mixed', 'blocks.1.outline.0.kind', 'person'];
        yield 'valid data with an error' => ['mixed', 'blocks.3.error', ['line' => 13, 'column' => 1, 'code' => 'depth']];
        yield 'invalid data without an error' => ['mixed', 'blocks.3.valid', false];
        yield 'json data with a table' => ['mixed', 'blocks.3.table', ['delimiter' => ',']];
        yield 'csv data with lines' => ['mixed', 'blocks.4.lines', [[['t', 'a,b']]]];
        yield 'highlighted csv' => ['mixed', 'blocks.4.highlighted', true];
        yield 'csv with a tab delimiter' => ['mixed', 'blocks.4.table.delimiter', "\t"];
        yield 'head without a header' => ['mixed', 'blocks.4.table.header', false];
        yield 'head of the wrong width' => ['mixed', 'blocks.4.table.head', ['a']];
        yield 'body longer than the rows' => ['mixed', 'blocks.4.table.body', [['1', '2'], ['3', '4']]];
        yield 'cell with a newline' => ['mixed', 'blocks.4.table.body.0.0', "1\n2"];
        yield 'cell too long' => ['mixed', 'blocks.4.table.body.0.0', str_repeat('c', 202)];
        yield 'cell not a string' => ['mixed', 'blocks.4.table.body.0.0', 1];
        yield 'row too wide' => ['mixed', 'blocks.4.table.body.0', array_fill(0, 21, 'x')];
        yield 'no columns' => ['mixed', 'blocks.4.table.columns', 0];
        yield 'rows beyond the block' => ['mixed', 'blocks.4.table.rows', 3];
        yield 'table extra member' => ['mixed', 'blocks.4.table.style', 'x'];
        yield 'log levels missing one' => ['mixed', 'blocks.2.levels.fatal', self::DROP];
        yield 'log level count beyond the lines' => ['mixed', 'blocks.2.levels.info', 4];
        yield 'diff ops of the wrong length' => ['mixed', 'blocks.5.ops', ['meta']];
        yield 'unknown diff op' => ['mixed', 'blocks.5.ops.0', 'exec'];
        yield 'diff counts beyond the lines' => ['mixed', 'blocks.5.added', 6];
        yield 'markdown heading in a mixed document' => ['mixed', 'blocks.6', ['type' => 'rule', 'from' => 24, 'to' => 24]];
        yield 'heading level 7' => ['markdown', 'blocks.0.level', 7];
        yield 'heading over three lines' => ['markdown', 'blocks.0.to', 3];
        yield 'unordered list with a start' => ['markdown', 'blocks.1.ordered', false];
        yield 'list without items' => ['markdown', 'blocks.1.items', []];
        yield 'list item outside its block' => ['markdown', 'blocks.1.items.1.to', 5];
        yield 'overlapping list items' => ['markdown', 'blocks.1.items.1.from', 3];
        yield 'list depth 4' => ['markdown', 'blocks.1.items.0.depth', 4];
        yield 'task as a string' => ['markdown', 'blocks.1.items.0.task', 'yes'];
        yield 'quote depth 0' => ['markdown', 'blocks.2.depth', 0];
        yield 'rule over two lines' => ['markdown', 'blocks.3.to', 9];
        yield 'markdown blocks in the text view' => ['markdown', 'view', 'text'];
        yield 'two blocks in the code view' => ['code', 'blocks.1', ['type' => 'code', 'from' => 3, 'to' => 3]];
        yield 'code view block from line 2' => ['code', 'blocks.0.from', 2];
        yield 'code view block without the whole source' => ['code', 'blocks.0.source', 'fence'];
        yield 'paragraph in the code view' => ['code', 'blocks.0', ['type' => 'paragraph', 'from' => 1, 'to' => 2, 'dir' => 'ltr', 'lang' => null, 'reflow' => false, 'joins' => [], 'lines' => [[['t', 'x = 1']], [['t', 'y = 2']]]]];
        yield 'code block in the text view' => ['text', 'blocks.0', ['type' => 'code', 'from' => 1, 'to' => 2, 'lang' => 'python', 'confidence' => 90, 'source' => 'detect', 'fence' => null, 'highlighted' => false, 'outline' => [], 'lines' => [[['tx', 'one']], [['tx', 'two']]]]];
    }

    #[DataProvider('hostile')]
    public function test_hostile_documents_are_refused(string $base, string $path, mixed $value): void
    {
        $data = $value === self::DROP ? self::without(self::base($base), $path) : self::patched(self::base($base), $path, $value);
        $this->expectException(CoreUnavailable::class);
        self::parse($data);
    }

    public function test_every_base_document_is_valid(): void
    {
        foreach (['mixed', 'markdown', 'code', 'text'] as $name) {
            $this->assertInstanceOf(Document::class, self::parse(self::base($name)), $name);
        }
    }

    public function test_links_that_fail_the_href_check_render_as_their_source(): void
    {
        foreach ([
            'javascript:alert(1)',
            'data:text/html,<script>',
            '//evil.example/x',
            'https://example.org/"onmouseover="x',
            'https://example.org/<script>',
            'https://example.org/a b',
            'https://example.org/\\x',
            'https://exa_mple.org/',
            'https://example.org/'.str_repeat('a', Limits::URL_BYTES_MAX),
            "https://example.org/\u{00E9}",
        ] as $href) {
            $data = self::patched(self::mixed(), 'blocks.0.lines.0.1.2', $href);
            $paragraph = self::parse($data)->blocks[0];
            $this->assertInstanceOf(ParagraphBlock::class, $paragraph);
            $this->assertSame(['t', 'https://example.org/issues/12'], $paragraph->lines[0][1], $href);
        }
        $this->assertTrue(Link::safe('https://xn--80ak6aa92e.com/path?q=1#top'));
        $this->assertTrue(Link::safe('http://example.org:8080'));
    }

    public function test_link_and_span_budgets_are_enforced(): void
    {
        $line = array_fill(0, Limits::LINE_LINKS_MAX + 1, ['l', 'https://example.org', 'https://example.org', 'https://example.org']);
        $this->assertRefused(self::patched(self::mixed(), 'blocks.0.lines.0', $line));
        $this->assertRefused(self::patched(self::mixed(), 'blocks.0.lines.0', array_fill(0, Limits::LINE_SPANS_MAX + 1, ['t', 'a'])));

        $lines = intdiv(Limits::LINKS_MAX, Limits::LINE_LINKS_MAX) + 1;
        $text = implode("\n", array_fill(0, $lines, str_repeat('https://example.org ', Limits::LINE_LINKS_MAX)));
        $links = array_fill(0, $lines, array_fill(0, Limits::LINE_LINKS_MAX, ['l', 'https://example.org', 'https://example.org', 'https://example.org']));
        $this->assertRefused(self::patched(self::textDocument($text), 'blocks.0.lines', $links));

        $lines = intdiv(Limits::SPANS_MAX, Limits::LINE_SPANS_MAX) + 1;
        $text = implode("\n", array_fill(0, $lines, str_repeat('ab', Limits::LINE_SPANS_MAX)));
        $spans = array_fill(0, $lines, array_fill(0, Limits::LINE_SPANS_MAX, ['t', 'ab']));
        $this->assertRefused(self::patched(self::textDocument($text), 'blocks.0.lines', $spans));
    }

    public function test_the_caller_bounds_limit_the_shown_part(): void
    {
        $text = implode("\n", array_fill(0, 1200, 'line'))."\n";
        $this->assertInstanceOf(Document::class, self::parse(self::textDocument($text)));
        $this->assertRefused(self::textDocument($text), 1000, 262_144);
        $this->assertRefused(self::textDocument("abc\n"), 10, 3);
        $tooMany = self::patched(self::textDocument("x\n"), 'blocks', array_fill(0, Limits::BLOCKS_MAX + 1, ['type' => 'rule', 'from' => 1, 'to' => 1]));
        $this->assertRefused($tooMany);
    }

    public function test_prose_keeps_joiners_and_variation_selectors(): void
    {
        $text = "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645} \u{2764}\u{FE0F}\n";
        $data = self::patched(self::textDocument($text), 'blocks.0.dir', 'rtl');
        $paragraph = self::parse($data)->blocks[0];
        $this->assertInstanceOf(ParagraphBlock::class, $paragraph);
        $this->assertSame('rtl', $paragraph->dir);
        $this->assertTrue(Markers::hidden("a\u{200C}b", false));
        $this->assertFalse(Markers::hidden("a\u{200C}b", true));
        $this->assertTrue(Markers::hidden("a\u{200B}b", true));
        $this->assertFalse(Markers::hidden("tab\tand space", false));
    }

    public function test_every_marker_character_is_known_and_hidden(): void
    {
        $ranges = [[0x01, 0x08], [0x0B, 0x0C], [0x0D, 0x0D], [0x0E, 0x1F], [0x7F, 0x9F], [0xAD, 0xAD], [0x34F, 0x34F], [0x61C, 0x61C],
            [0x115F, 0x1160], [0x17B4, 0x17B5], [0x180B, 0x180F], [0x200B, 0x200F], [0x2028, 0x202E], [0x2060, 0x2064], [0x2066, 0x206F],
            [0x3164, 0x3164], [0xFE00, 0xFE0F], [0xFEFF, 0xFEFF], [0xFFA0, 0xFFA0], [0xFFF9, 0xFFFB], [0x1D173, 0x1D17A], [0xE0000, 0xE007F], [0xE0100, 0xE01EF]];
        foreach ($ranges as [$first, $last]) {
            for ($point = $first; $point <= $last; $point++) {
                $hex = sprintf('%04X', $point);
                $this->assertSame($point, Markers::codePoint($hex), $hex);
                $char = (string) mb_chr($point, 'UTF-8');
                $this->assertTrue(Markers::hidden('a'.$char, false), $hex);
                $kept = in_array($point, [0x200C, 0x200D, 0xFE0E, 0xFE0F], true);
                $this->assertSame(! $kept, Markers::hidden('a'.$char, true), $hex);
            }
        }
        foreach (['0009', '000A', '0020', '00A0', '202F', '2065', 'FE10', '0041', '1F600'] as $hex) {
            $this->assertNull(Markers::codePoint($hex), $hex);
        }
    }

    public function test_an_empty_content_counts_one_line_as_line_count_does(): void
    {
        $empty = self::patched(self::patched(self::patched(self::codeDocument(''), 'stats.lines', 1), 'shown.lines', 1), 'blocks', [[
            'type' => 'code', 'from' => 1, 'to' => 1, 'lang' => 'text', 'confidence' => 0, 'source' => 'whole', 'fence' => null,
            'highlighted' => false, 'outline' => [], 'lines' => [[]],
        ]]);
        $document = self::parse($empty);
        $this->assertSame(1, $document->stats->lines);
        $this->assertSame('', $document->text());
        $this->assertRefused(self::patched($empty, 'stats.lines', 2));
    }

    public function test_the_text_view_and_embed_bounds_are_accepted(): void
    {
        $document = self::parse(self::base('text'), 1000, 262_144);
        $this->assertSame('text', $document->view);
        $this->assertSame(4, $document->shownLines);
    }

    public function test_exact_text_is_rebuilt_only_when_it_matches_the_stats(): void
    {
        $text = "first line with https://example.org\nsecond\n\nthird";
        $data = self::patched(self::textDocument($text), 'blocks.0.lines.0', [['t', 'first line with '], ['l', 'https://example.org', 'https://example.org', 'https://example.org']]);
        $this->assertSame($text, self::parse($data)->text());

        $crlf = self::patched(self::patched(self::patched(self::textDocument("a\nb\n"), 'stats.bytes', 6), 'stats.chars', 6), 'observations.line_endings', 'crlf');
        $this->assertSame("a\r\nb\r\n", self::parse($crlf)->text());

        $bom = self::patched(self::patched(self::patched(self::textDocument("hi\n"), 'stats.bytes', 6), 'stats.chars', 4), 'observations.bom', true);
        $this->assertSame("\u{FEFF}hi\n", self::parse($bom)->text());

        $marker = self::patched(self::patched(self::patched(self::textDocument("a\rb\n"), 'blocks.0.lines.0', [['t', 'a'], ['x', '000D'], ['t', 'b']]), 'observations.controls', 1), 'observations.controls_line', 1);
        $this->assertSame("a\rb\n", self::parse($marker)->text());

        $code = self::codeDocument("x = 1\n\ny = 2\n");
        $this->assertSame("x = 1\n\ny = 2\n", self::parse($code)->text());

        $spaces = self::patched(self::patched(self::textDocument("a\n\nb\n"), 'stats.bytes', 6), 'stats.chars', 6);
        $this->assertNull(self::parse($spaces)->text());
        $this->assertNull(self::parse(self::patched(self::textDocument("a\n"), 'kind', 'markdown'))->text());
        $this->assertNull(self::parse(self::patched(self::textDocument("a\n"), 'degraded', 'spans'))->text());
        $this->assertNull(self::parse(self::patched(self::textDocument("a\nb\n"), 'observations.line_endings', 'mixed'))->text());
        $truncated = self::patched(self::patched(self::textDocument("a\nb\n"), 'shown', ['lines' => 1, 'bytes' => 2]), 'truncated', true);
        $truncated = self::patched($truncated, 'blocks.0', ['type' => 'paragraph', 'from' => 1, 'to' => 1, 'dir' => 'ltr', 'lang' => null, 'reflow' => false, 'joins' => [], 'lines' => [[['t', 'a']]]]);
        $this->assertNull(self::parse($truncated)->text());
    }

    public function test_view_content_accepts_documents_and_envelopes_only(): void
    {
        $content = ViewContent::fromArray(self::documentContent(self::base('text')), 10, 1000);
        $this->assertSame('document', $content->mode);
        $this->assertSame('text', $content->view);
        $this->assertInstanceOf(Document::class, $content->document);
        $this->assertSame('RFhF', ViewContent::fromArray(['mode' => 'encrypted', 'envelope' => 'RFhF'], 10, 1000)->envelope);

        foreach ([
            ['mode' => 'highlighted', 'lines' => [], 'truncated' => false],
            ['mode' => 'plain', 'lines' => [], 'truncated' => false],
            ['mode' => 'document', 'view' => 'auto', 'document' => self::base('text')],
            ['mode' => 'document', 'view' => 'text', 'document' => self::base('text'), 'html' => '<b>'],
            ['mode' => 'document', 'view' => 'text'],
            ['mode' => 'encrypted', 'envelope' => 'x', 'extra' => 1],
            ['mode' => 'encrypted'],
        ] as $data) {
            try {
                ViewContent::fromArray($data, 10, 1000);
                $this->fail('accepted '.json_encode($data));
            } catch (CoreUnavailable $exception) {
                $this->assertSame('malformed', $exception->reason);
            }
        }
    }

    public function test_closed_lists_match_the_site_and_the_spec(): void
    {
        $this->assertSame(array_column(Kind::cases(), 'value'), explode('|', Kind::PATTERN));
        $this->assertSame(['text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art'], array_column(Kind::cases(), 'value'));
        $this->assertNull(Kind::parse('person'));
        $this->assertNull(Kind::parse(1));
        $this->assertSame(Kind::Art, Kind::parse('art'));
        $this->assertCount(27, Vocabulary::LANGS);
        $this->assertCount(26, Vocabulary::SCRIPTS);
        $this->assertCount(39, Vocabulary::LANGUAGES);
        $this->assertCount(22, Vocabulary::CLASSES);
    }

    public function test_data_errors_carry_a_code_of_their_format_and_a_position_in_the_content(): void
    {
        $invalid = static fn (array $error): array => self::patched(self::patched(self::mixed(), 'blocks.4.valid', false), 'blocks.4.error', $error);
        $block = self::parse($invalid(['line' => 16, 'column' => 3, 'code' => 'field_count']))->blocks[4];
        $this->assertInstanceOf(DataBlock::class, $block);
        $this->assertSame(['line' => 16, 'column' => 3, 'code' => 'field_count'], ['line' => $block->error?->line, 'column' => $block->error?->column, 'code' => $block->error?->code]);
        foreach ([
            ['line' => 16, 'column' => 3, 'code' => 'unclosed_tag'],
            ['line' => 16, 'column' => 3, 'code' => 'depth'],
            ['line' => 0, 'column' => 3, 'code' => 'field_count'],
            ['line' => 26, 'column' => 3, 'code' => 'field_count'],
            ['line' => 16, 'column' => 0, 'code' => 'field_count'],
            ['line' => 16, 'column' => 3, 'code' => 'field_count', 'hint' => 'x'],
        ] as $error) {
            $this->assertRefused($invalid($error));
        }
    }

    /** @param array<array-key, mixed> $data */
    private function assertRefused(array $data, int $maxLines = Limits::SHOWN_LINES_MAX, int $maxBytes = Limits::SHOWN_BYTES_MAX): void
    {
        try {
            self::parse($data, $maxLines, $maxBytes);
            $this->fail('accepted a document beyond its limits');
        } catch (CoreUnavailable $exception) {
            $this->assertSame('malformed', $exception->reason);
        }
    }
}

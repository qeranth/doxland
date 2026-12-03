<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Diff;
use App\Core\Data\DiffLine;
use App\View\DiffTable;
use Tests\TestCase;

final class DiffTableTest extends TestCase
{
    /** @return array<string, mixed> */
    private static function data(): array
    {
        return [
            'from' => 2,
            'to' => 3,
            'mode' => 'lines',
            'identical' => false,
            'stats' => ['added' => 2, 'removed' => 1, 'unchanged' => 2],
            'hunks' => [[
                'old_start' => 10, 'old_count' => 3, 'new_start' => 10, 'new_count' => 4,
                'lines' => [
                    ['eq', 10, 10, [['t', 'server {']], false],
                    ['del', 11, null, [['t', '    listen '], ['d', '<8080>'], ['t', ";\u{202E}"]], false],
                    ['ins', null, 11, [['t', '    listen '], ['a', '"127.0.0.1&8080"'], ['t', ';']], false],
                    ['ins', null, 12, [['a', '<script>alert(1)</script>']], true],
                    ['eq', 12, 13, [['t', '}']], false],
                ],
            ]],
            'truncated' => false,
        ];
    }

    private static function diff(): Diff
    {
        return Diff::fromArray(self::data(), 2, 3);
    }

    public function test_the_unified_table_has_one_row_per_line_and_escapes_every_segment(): void
    {
        $html = DiffTable::unified(self::diff())->toHtml();
        $this->assertStringStartsWith('<table class="paste-diff" dir="ltr" data-user-content><tbody>', $html);
        $this->assertStringContainsString('<tr class="d-hunk"><td colspan="4">@@ -10,3 +10,4 @@</td></tr>', $html);
        $this->assertSame(2, mb_substr_count($html, '<tr class="d-eq">'));
        $this->assertSame(1, mb_substr_count($html, '<tr class="d-del">'));
        $this->assertSame(2, mb_substr_count($html, '<tr class="d-ins">'));
        $this->assertStringContainsString('<tr class="d-del"><td class="dn">11</td><td class="dn"></td><td class="ds">-</td><td class="dc">    listen <del>&lt;8080&gt;</del>;<span class="t-cc">[U+202E]</span></td></tr>', $html);
        $this->assertStringContainsString('<ins>&quot;127.0.0.1&amp;8080&quot;</ins>', $html);
        $this->assertStringContainsString('<ins class="d-whole">&lt;script&gt;alert(1)&lt;/script&gt;</ins><span class="d-cut">…</span>', $html);
        $this->assertStringNotContainsString('<script', $html);
        $this->assertStringNotContainsString("\u{202E}", $html);
    }

    public function test_the_side_by_side_table_pairs_deletions_with_insertions_in_order(): void
    {
        $html = DiffTable::split(self::diff())->toHtml();
        $this->assertStringStartsWith('<table class="paste-diff paste-diff-split" dir="ltr" data-user-content><colgroup><col class="c-num"><col><col class="c-num"><col></colgroup><tbody>', $html);
        $this->assertSame(4, mb_substr_count($html, '<tr class="d-row">'));
        $this->assertStringContainsString('<tr class="d-row"><td class="dn">10</td><td class="dc">server {</td><td class="dn">10</td><td class="dc">server {</td></tr>', $html);
        $this->assertMatchesRegularExpression('#<tr class="d-row"><td class="dn">11</td><td class="dc d-del">.*?</td><td class="dn">11</td><td class="dc d-ins">.*?</td></tr>#', $html);
        $this->assertStringContainsString('<tr class="d-row"><td class="dn d-none"></td><td class="dc d-none"></td><td class="dn">12</td><td class="dc d-ins">', $html);
        $this->assertStringContainsString('<td class="dn">12</td><td class="dc">}</td><td class="dn">13</td><td class="dc">}</td>', $html);
        $this->assertStringNotContainsString('<script', $html);
    }

    public function test_pairing_restarts_after_equal_lines_and_after_insertions(): void
    {
        $rows = DiffTable::pairs([
            DiffLine::fromList(['del', 1, null, [['t', 'a']], false]),
            DiffLine::fromList(['del', 2, null, [['t', 'b']], false]),
            DiffLine::fromList(['ins', null, 1, [['t', 'c']], false]),
            DiffLine::fromList(['eq', 3, 2, [['t', 'd']], false]),
            DiffLine::fromList(['ins', null, 3, [['t', 'e']], false]),
            DiffLine::fromList(['del', 4, null, [['t', 'f']], false]),
            DiffLine::fromList(['ins', null, 4, [['t', 'g']], false]),
        ]);
        $shape = array_map(static fn (array $row): string => ($row[0]->kind ?? '-').'/'.($row[1]->kind ?? '-'), $rows);
        $this->assertSame(['del/ins', 'del/-', 'eq/eq', '-/ins', 'del/ins'], $shape);
    }
}

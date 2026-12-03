<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\AsciiChart;
use App\View\Format;
use InvalidArgumentException;
use Tests\TestCase;

final class AsciiChartTest extends TestCase
{
    /** @return list<string> */
    private static function labels(int $count): array
    {
        $labels = [];
        for ($day = 1; $day <= $count; $day++) {
            $labels[] = '10-'.mb_str_pad((string) $day, 2, '0', STR_PAD_LEFT);
        }

        return $labels;
    }

    public function test_a_thirty_day_chart_has_ten_rows_an_axis_and_ticks_every_five_days(): void
    {
        $values = array_map(static fn (int $day): int => $day * 4, range(1, 30));
        $chart = AsciiChart::columns($values, AsciiChart::ticks(self::labels(30)), static fn (int $value): string => (string) $value);
        $lines = explode("\n", $chart);
        $this->assertCount(12, $lines);
        $this->assertStringStartsWith('200 |', $lines[0]);
        $this->assertStringStartsWith('100 |', $lines[5]);
        $this->assertStringStartsWith('  0 +', $lines[10]);
        $this->assertSame(6, mb_substr_count($lines[10], '+') - 1);
        $this->assertStringStartsWith('  0 +-+---------+', $lines[10]);
        $this->assertStringStartsWith('      10-01     10-06     10-11', $lines[11]);
        $this->assertSame(mb_strpos($lines[10], '+', 5), mb_strpos($lines[11], '1'));
        foreach ($lines as $line) {
            $this->assertMatchesRegularExpression('/\A[#.|\-+0-9 ]*\z/', $line);
            $this->assertLessThanOrEqual(5 + 30 * AsciiChart::COLUMN_WIDTH + 2, mb_strlen($line));
        }
        $last = array_filter(array_slice($lines, 0, 10), static fn (string $line): bool => mb_substr($line, 5 + 30 * AsciiChart::COLUMN_WIDTH - 1, 1) === '#');
        $this->assertCount(6, $last);
    }

    public function test_bars_scale_to_the_peak_and_keep_small_values_visible(): void
    {
        $this->assertSame(10, AsciiChart::scale(0));
        $this->assertSame(10, AsciiChart::scale(7));
        $this->assertSame(50, AsciiChart::scale(37));
        $this->assertSame(200, AsciiChart::scale(120));
        $this->assertSame(1000, AsciiChart::scale(1000));
        $this->assertSame(0, AsciiChart::height(0, 50));
        $this->assertSame(1, AsciiChart::height(1, 50));
        $this->assertSame(10, AsciiChart::height(50, 50));
        $this->assertSame(10, AsciiChart::height(99, 50));
        $this->assertSame(['#', str_repeat('.', 39)], AsciiChart::bar(1, 10_000));
        $this->assertSame([str_repeat('#', 40), ''], AsciiChart::bar(9, 9));
        $this->assertSame(['', str_repeat('.', 40)], AsciiChart::bar(0, 9));
        $this->assertSame(['', str_repeat('.', 40)], AsciiChart::bar(5, 0));
    }

    public function test_labels_can_only_add_digits_and_dashes(): void
    {
        $chart = AsciiChart::columns([3, 0, 9], [0 => '<b>10-01</b>', 2 => '"10-03"'], static fn (int $value): string => '<'.$value.'>');
        $this->assertStringNotContainsString('<', $chart);
        $this->assertStringNotContainsString('"', $chart);
        $this->assertStringContainsString('10-01', $chart);
    }

    public function test_the_y_axis_uses_the_digits_of_the_locale(): void
    {
        app()->setLocale('fa');
        $chart = AsciiChart::columns([5, 15], [], Format::digits(...));
        $this->assertStringContainsString('۲۰ |', $chart);
        $this->assertStringContainsString('۰ +', $chart);
    }

    public function test_empty_and_oversized_series_are_refused(): void
    {
        $this->expectException(InvalidArgumentException::class);
        AsciiChart::columns(array_fill(0, AsciiChart::MAX_COLUMNS + 1, 1), [], static fn (int $value): string => (string) $value);
    }
}

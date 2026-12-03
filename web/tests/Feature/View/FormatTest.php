<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\Format;
use Carbon\CarbonImmutable;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\TestCase;

final class FormatTest extends TestCase
{
    protected function tearDown(): void
    {
        app()->setLocale('en');
        parent::tearDown();
    }

    public function test_table_digits_follow_the_locale_without_grouping(): void
    {
        $this->assertSame('9120', Format::digits(9120));
        $this->assertSame('0', Format::digits(0));
        app()->setLocale('fa');
        $this->assertSame('۹۱۲۰', Format::digits(9120));
        app()->setLocale('ar');
        $this->assertMatchesRegularExpression('/\A9120\z|\A٩١٢٠\z/u', Format::digits(9120));
        app()->setLocale('pt-BR');
        $this->assertSame('1234567', Format::digits(1_234_567));
    }

    public function test_grouped_numbers_use_the_locale(): void
    {
        $this->assertSame('48,213', Format::number(48213));
        app()->setLocale('de');
        $this->assertSame('48.213', Format::number(48213));
    }

    #[DataProvider('sizes')]
    public function test_sizes_pick_the_unit_after_rounding(int $bytes, string $expected): void
    {
        $this->assertSame($expected, Format::size($bytes));
    }

    /** @return iterable<string, array{int, string}> */
    public static function sizes(): iterable
    {
        yield 'zero' => [0, '0 B'];
        yield 'negative is clamped' => [-5, '0 B'];
        yield 'last byte value' => [1023, '1,023 B'];
        yield 'one kib' => [1024, '1.0 KiB'];
        yield 'fractional kib' => [1234, '1.2 KiB'];
        yield 'rounds into mib instead of 1024.0 kib' => [1_048_575, '1.0 MiB'];
        yield 'just below the rounding edge' => [1_048_473, '1,023.9 KiB'];
        yield 'paste limit' => [2_097_152, '2.0 MiB'];
        yield 'gib' => [5 * 1_073_741_824, '5.0 GiB'];
        yield 'beyond gib stays in gib' => [PHP_INT_MAX, '8,589,934,592.0 GiB'];
    }

    public function test_sizes_are_localised(): void
    {
        app()->setLocale('tr');
        $this->assertSame('1,2 KiB', Format::size(1234));
    }

    #[DataProvider('titles')]
    public function test_titles_are_cleaned_for_single_line_display(string $raw, string $expected): void
    {
        $this->assertSame($expected, Format::cleanTitle($raw));
    }

    /** @return iterable<string, array{string, string}> */
    public static function titles(): iterable
    {
        yield 'plain' => ['nginx notes', 'nginx notes'];
        yield 'bidi overrides removed' => ["user\u{202E}txt.exe", 'usertxt.exe'];
        yield 'isolates and marks removed' => ["\u{2066}a\u{2069}\u{200F}b\u{061C}", 'ab'];
        yield 'controls become spaces and collapse' => ["a\tb\n\nc\u{0085}d\u{2028}e", 'a b c d e'];
        yield 'surrounding space trimmed' => ["  spaced  \u{3000}", 'spaced'];
        yield 'empty is untitled' => ['', 'untitled'];
        yield 'only spaces is untitled' => ["  \t ", 'untitled'];
        yield 'only invisible characters is untitled' => ["\u{200B}\u{2060}\u{FEFF}\u{00AD}\u{3164}", 'untitled'];
        yield 'invisible padding around text kept as is' => ["\u{200B}x", "\u{200B}x"];
        yield 'invalid utf-8 scrubbed' => ["ok\xff", 'ok?'];
        yield 'markup is left for the escaper' => ['<b>x</b>', '<b>x</b>'];
    }

    public function test_long_titles_are_cut_with_an_ellipsis(): void
    {
        $title = Format::cleanTitle(str_repeat('w', 500));
        $this->assertSame(Format::TITLE_MAX_CHARS, mb_strlen($title));
        $this->assertStringEndsWith('…', $title);
        $this->assertSame(str_repeat('é', 120), Format::cleanTitle(str_repeat('é', 120)));
    }

    public function test_untitled_follows_the_locale(): void
    {
        app()->setLocale('tr');
        $this->assertNotSame('untitled', Format::cleanTitle(''));
    }

    public function test_dates_and_stamps_use_gregorian_utc_with_locale_digits(): void
    {
        $time = CarbonImmutable::parse('2026-10-31T23:30:00+02:00');
        $this->assertSame('2026-10-31', Format::date($time));
        $this->assertSame('2026-10-31 21:30', Format::time($time));
        $this->assertSame('2026-10-31 21:30 UTC', Format::timeUtc($time));
        $this->assertSame('2026-10-31T21:30:00Z', Format::iso($time));
        $this->assertSame('Oct 31', Format::compactDate($time));
        app()->setLocale('fa');
        $this->assertSame('۲۰۲۶-۱۰-۳۱', Format::date($time));
        app()->setLocale('ja');
        $this->assertSame('2026-10-31', Format::date($time));
    }
}

<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\AsciiDigits;
use App\View\ErrorArt;
use Tests\TestCase;

final class AsciiArtTest extends TestCase
{
    public function test_digits_draw_five_rows_with_a_gap_between_glyphs(): void
    {
        $art = AsciiDigits::render('404');
        $rows = explode("\n", $art);
        $this->assertCount(AsciiDigits::ROWS, $rows);
        $this->assertSame('|___|  |   |  |___|', $rows[2]);
        $this->assertStringContainsString('|___|', $art);
    }

    public function test_digits_skip_other_characters_without_a_leading_gap(): void
    {
        $this->assertSame(AsciiDigits::render('4'), AsciiDigits::render('x4'));
        $this->assertSame(AsciiDigits::render('41'), AsciiDigits::render("4\u{0664}<b>1"));
        $this->assertSame('', AsciiDigits::render('x'));
        $this->assertSame('', AsciiDigits::render(''));
    }

    public function test_digits_are_bounded(): void
    {
        $art = AsciiDigits::render(str_repeat('8', 1000));
        $this->assertSame(AsciiDigits::render(str_repeat('8', AsciiDigits::MAX_DIGITS)), $art);
        $this->assertLessThanOrEqual(AsciiDigits::MAX_DIGITS * 7, max(array_map(mb_strlen(...), explode("\n", $art))));
    }

    public function test_every_error_art_is_small_plain_ascii_without_words(): void
    {
        foreach ([...ErrorArt::statuses(), 400, 418, 599] as $status) {
            $art = ErrorArt::for($status);
            $rows = explode("\n", $art);
            $this->assertLessThanOrEqual(ErrorArt::MAX_ROWS, count($rows), (string) $status);
            foreach ($rows as $row) {
                $this->assertMatchesRegularExpression('/\A[\x20-\x7e]*\z/', $row);
                $this->assertLessThanOrEqual(ErrorArt::MAX_COLUMNS, mb_strlen($row), (string) $status);
                $this->assertSame(rtrim($row), $row);
                $this->assertDoesNotMatchRegularExpression('/[A-Za-z]{2,}/', $row);
            }
        }
    }

    public function test_the_six_error_pages_each_get_their_own_art(): void
    {
        $this->assertSame([404, 410, 419, 429, 500, 503], ErrorArt::statuses());
        $arts = array_map(ErrorArt::for(...), ErrorArt::statuses());
        $this->assertCount(6, array_unique($arts));
        $this->assertNotContains(ErrorArt::for(400), $arts);
        $this->assertSame(ErrorArt::for(400), ErrorArt::for(451));
    }
}

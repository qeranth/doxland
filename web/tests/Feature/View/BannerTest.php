<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\Banner;
use InvalidArgumentException;
use PHPUnit\Framework\Attributes\DataProvider;
use Symfony\Component\HttpKernel\Exception\NotFoundHttpException;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class BannerTest extends TestCase
{
    use RendersPages;

    public function test_large_banner_fits_the_desktop_header(): void
    {
        $art = Banner::art('large');
        $rows = explode("\n", $art);
        $this->assertCount(6, $rows);
        $this->assertLessThanOrEqual(Banner::LARGE_MAX_COLUMNS, Banner::columns($art));
        $this->assertGreaterThanOrEqual(70, Banner::columns($art));
    }

    public function test_small_banner_fits_a_320_pixel_screen(): void
    {
        $art = Banner::art('small');
        $this->assertCount(4, explode("\n", $art));
        $this->assertLessThanOrEqual(Banner::SMALL_MAX_COLUMNS, Banner::columns($art));
        $this->assertLessThanOrEqual(288, (int) ceil(Banner::columns($art) * 13 * 0.6));
    }

    public function test_the_compact_banner_is_the_contract_art_and_fits_a_320_pixel_screen(): void
    {
        $this->assertSame(" _   _         _       _\n| \\ / \\ \\/ |  |_| |\\| | \\\n|_/ \\_/ /\\ |_ | | | | |_/", Banner::art('mini'));
        $this->assertSame(25, Banner::columns(Banner::art('mini')));
        $this->assertSame(Banner::MINI_MAX_COLUMNS, Banner::columns(Banner::art('mini')));
        $this->assertLessThanOrEqual(288, (int) ceil(Banner::columns(Banner::art('mini')) * 12 * 0.6));
        $this->assertStringNotContainsString('<', Banner::mini()->toHtml());
    }

    public function test_banners_use_only_the_outline_character_set_without_trailing_space(): void
    {
        foreach (['large', 'small', 'mini'] as $size) {
            foreach (explode("\n", Banner::art($size)) as $row) {
                $this->assertMatchesRegularExpression('/\A[ _|\/\\\\<>]+\z/', $row);
                $this->assertSame(rtrim($row), $row);
            }
        }
    }

    public function test_banners_are_escaped_for_html(): void
    {
        $html = (string) Banner::large();
        $this->assertStringNotContainsString('<', $html);
        $this->assertStringNotContainsString('>', $html);
        $this->assertStringContainsString('&gt;', $html);
        $this->assertStringContainsString('&lt;', (string) Banner::large());
        $this->assertStringContainsString('&gt;&lt;', (string) Banner::small());
    }

    public function test_unknown_sizes_are_refused(): void
    {
        $this->expectException(InvalidArgumentException::class);
        Banner::art('huge');
    }

    /**
     * @param  array<string, list<string>>  $glyphs
     */
    #[DataProvider('brokenCompositions')]
    public function test_compose_refuses_broken_glyph_sets(array $glyphs, string $word, int $gap, int $limit, string $message): void
    {
        $this->expectException(InvalidArgumentException::class);
        $this->expectExceptionMessage($message);
        Banner::compose($glyphs, $word, $gap, $limit);
    }

    /** @return iterable<string, array{array<string, list<string>>, string, int, int, string}> */
    public static function brokenCompositions(): iterable
    {
        $ok = ['A' => ['_ ', '|_']];
        yield 'lowercase word' => [$ok, 'a', 1, 80, 'capital letters'];
        yield 'empty word' => [$ok, '', 1, 80, 'capital letters'];
        yield 'word too long' => [$ok, str_repeat('A', 17), 1, 80, 'capital letters'];
        yield 'missing glyph' => [$ok, 'AB', 1, 80, 'no glyph for B'];
        yield 'uneven rows' => [['A' => ['__', '|']], 'A', 1, 80, 'differ in width'];
        yield 'uneven heights' => [['A' => ['__', '||'], 'B' => ['__']], 'AB', 1, 80, 'different height'];
        yield 'letters inside art' => [['A' => ['ab']], 'A', 1, 80, 'outside the banner set'];
        yield 'empty glyph' => [['A' => []], 'A', 1, 80, 'empty glyph'];
        yield 'negative gap' => [$ok, 'A', -1, 80, 'gap out of range'];
        yield 'too wide' => [$ok, 'AAAA', 1, 5, 'wider than 5 columns'];
    }

    public function test_compose_joins_glyphs_with_the_gap_and_trims_rows(): void
    {
        $art = Banner::compose(['A' => [' _ ', '|_|'], 'B' => ['   ', '|  ']], 'AB', 2, 20);
        $this->assertSame(" _\n|_|  |", $art);
    }

    public function test_layout_centres_both_banners_left_to_right(): void
    {
        $html = $this->page('/nowhere', 'errors.404', ['exception' => new NotFoundHttpException]);
        $this->assertStringContainsString('<pre class="banner banner-lg" aria-hidden="true" dir="ltr">'.Banner::large().'</pre>', $html);
        $this->assertStringContainsString('<pre class="banner banner-sm" aria-hidden="true" dir="ltr">'.Banner::small().'</pre>', $html);
        $this->assertStringContainsString('<h1 class="sr-only">doxland</h1>', $html);
    }
}

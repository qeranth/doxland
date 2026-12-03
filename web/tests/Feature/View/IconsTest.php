<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\Theme;
use Illuminate\Support\Facades\File;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class IconsTest extends TestCase
{
    use RendersPages;

    private const GRID = [
        '................',
        '................',
        '..#######.......',
        '..##....##......',
        '..##.....##.....',
        '..##.....##.....',
        '..##.....##.....',
        '..##.....##.....',
        '..##.....##.....',
        '..##.....##.....',
        '..##.....##.....',
        '..##....##..###.',
        '..#######...###.',
        '................',
        '................',
        '................',
    ];

    private const PNGS = [
        'icons/apple-touch-icon.png' => [180, 10],
        'icons/icon-192.png' => [192, 12],
        'icons/icon-512.png' => [512, 32],
        'icons/icon-maskable-512.png' => [512, 20],
    ];

    private static function u32(string $bytes, int $offset): int
    {
        $value = unpack('N', $bytes, $offset);
        self::assertIsArray($value);
        self::assertIsInt($value[1]);

        return $value[1];
    }

    /** @return array{width: int, height: int, pixels: list<list<string>>} */
    private static function decode(string $png): array
    {
        self::assertSame("\x89PNG\r\n\x1a\n", mb_substr($png, 0, 8, '8bit'));
        $offset = 8;
        $total = mb_strlen($png, '8bit');
        $idat = '';
        $header = '';
        $chunks = [];
        while ($offset < $total) {
            $length = self::u32($png, $offset);
            $type = mb_substr($png, $offset + 4, 4, '8bit');
            $data = mb_substr($png, $offset + 8, $length, '8bit');
            self::assertSame(crc32($type.$data), self::u32($png, $offset + 8 + $length), $type);
            $chunks[] = $type;
            if ($type === 'IHDR') {
                $header = $data;
            } elseif ($type === 'IDAT') {
                $idat .= $data;
            }
            $offset += 12 + $length;
        }
        self::assertSame(['IHDR', 'IDAT', 'IEND'], $chunks);
        self::assertSame("\x08\x06\x00\x00\x00", mb_substr($header, 8, 5, '8bit'));
        $width = self::u32($header, 0);
        $height = self::u32($header, 4);
        $raw = gzuncompress($idat);
        self::assertIsString($raw);
        $stride = 1 + 4 * $width;
        self::assertSame($height * $stride, mb_strlen($raw, '8bit'));
        $pixels = [];
        for ($y = 0; $y < $height; $y++) {
            self::assertSame("\x01", mb_substr($raw, $y * $stride, 1, '8bit'));
            $line = array_map(ord(...), mb_str_split(mb_substr($raw, $y * $stride + 1, 4 * $width, '8bit'), 1, '8bit'));
            for ($i = 4; $i < 4 * $width; $i++) {
                $line[$i] = ($line[$i] + $line[$i - 4]) & 0xFF;
            }
            $row = [];
            for ($x = 0; $x < $width; $x++) {
                $row[] = implode(',', array_slice($line, 4 * $x, 4));
            }
            $pixels[] = $row;
        }

        return ['width' => $width, 'height' => $height, 'pixels' => $pixels];
    }

    private static function assertMark(string $png, int $size, int $cell, string $name): void
    {
        $image = self::decode($png);
        self::assertSame([$size, $size], [$image['width'], $image['height']], $name);
        $offset = intdiv($size - 16 * $cell, 2);
        for ($y = 0; $y < $size; $y++) {
            for ($x = 0; $x < $size; $x++) {
                $inside = $x >= $offset && $y >= $offset && $x < $offset + 16 * $cell && $y < $offset + 16 * $cell;
                $on = $inside && self::GRID[intdiv($y - $offset, $cell)][intdiv($x - $offset, $cell)] === '#';
                if ($image['pixels'][$y][$x] !== ($on ? '255,255,255,255' : '0,0,0,255')) {
                    self::fail($name.' differs from the mark at '.$x.','.$y);
                }
            }
        }
    }

    public function test_every_png_icon_is_the_mark_drawn_with_whole_cells(): void
    {
        foreach (self::PNGS as $file => [$size, $cell]) {
            self::assertMark(File::get(public_path($file)), $size, $cell, $file);
        }
    }

    public function test_the_maskable_icon_keeps_the_mark_inside_the_safe_circle(): void
    {
        $image = self::decode(File::get(public_path('icons/icon-maskable-512.png')));
        foreach ($image['pixels'] as $y => $row) {
            foreach ($row as $x => $pixel) {
                if ($pixel === '255,255,255,255') {
                    $this->assertLessThanOrEqual(0.4 * 512, hypot($x + 0.5 - 256, $y + 0.5 - 256), $x.','.$y);
                }
            }
        }
    }

    public function test_the_ico_holds_three_png_sizes_of_the_mark(): void
    {
        $ico = File::get(public_path('favicon.ico'));
        $this->assertSame("\x00\x00\x01\x00\x03\x00", mb_substr($ico, 0, 6, '8bit'));
        foreach ([16 => 1, 32 => 2, 48 => 3] as $size => $cell) {
            $entry = mb_substr($ico, 6 + 16 * ($cell - 1), 16, '8bit');
            $this->assertSame(chr($size).chr($size)."\x00\x00\x01\x00\x20\x00", mb_substr($entry, 0, 8, '8bit'));
            $length = unpack('V', $entry, 8);
            $offset = unpack('V', $entry, 12);
            $this->assertIsArray($length);
            $this->assertIsArray($offset);
            $this->assertIsInt($length[1]);
            $this->assertIsInt($offset[1]);
            self::assertMark(mb_substr($ico, $offset[1], $length[1], '8bit'), $size, $cell, 'favicon '.$size);
        }
    }

    public function test_the_svg_favicon_is_static_and_switches_to_the_light_variant(): void
    {
        $svg = File::get(public_path('favicon.svg'));
        $this->assertStringStartsWith('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"', $svg);
        $this->assertStringContainsString('shape-rendering="crispEdges"', $svg);
        $this->assertStringContainsString('@media (prefers-color-scheme:light){.b{fill:#ffffff}.m{fill:#000000}}', $svg);
        foreach (['<script', 'foreignObject', 'href', 'url(', '<image', '@import'] as $forbidden) {
            $this->assertStringNotContainsString($forbidden, $svg);
        }
        $this->assertDoesNotMatchRegularExpression('/\son[a-z]+=/', $svg);
        $lit = 0;
        preg_match_all('/<rect class="m" x="(\d+)" y="(\d+)" width="(\d+)" height="1"\/>/', $svg, $rects, PREG_SET_ORDER);
        foreach ($rects as [, $x, $y, $width]) {
            $this->assertSame(str_repeat('#', (int) $width), mb_substr(self::GRID[(int) $y], (int) $x, (int) $width));
            $lit += (int) $width;
        }
        $this->assertSame(mb_substr_count(implode('', self::GRID), '#'), $lit);
    }

    public function test_every_theme_has_a_manifest_with_its_own_colours_and_no_service_worker(): void
    {
        foreach (Theme::BACKGROUNDS as $theme => $colour) {
            $manifest = json_decode(File::get(public_path('manifest/'.$theme.'.webmanifest')), true, 8, JSON_THROW_ON_ERROR);
            $this->assertSame([
                'name' => 'doxland', 'short_name' => 'doxland', 'start_url' => '/', 'scope' => '/', 'display' => 'minimal-ui',
                'background_color' => $colour, 'theme_color' => $colour,
                'icons' => [
                    ['src' => '/icons/icon-192.png', 'sizes' => '192x192', 'type' => 'image/png', 'purpose' => 'any'],
                    ['src' => '/icons/icon-512.png', 'sizes' => '512x512', 'type' => 'image/png', 'purpose' => 'any'],
                    ['src' => '/icons/icon-maskable-512.png', 'sizes' => '512x512', 'type' => 'image/png', 'purpose' => 'maskable'],
                ],
            ], $manifest, $theme);
        }
        $this->assertFileDoesNotExist(public_path('sw.js'));
        $this->assertFileDoesNotExist(public_path('service-worker.js'));
    }

    public function test_every_page_links_the_icons_and_the_manifest_of_its_theme(): void
    {
        $html = $this->page('/search', 'search.form', ['query' => '', 'kind' => null], cookies: ['doxland_theme' => 'green']);
        $this->assertStringContainsString('<link rel="icon" href="http://127.0.0.1/favicon.svg" type="image/svg+xml">', $html);
        $this->assertStringContainsString('<link rel="icon" href="http://127.0.0.1/favicon.ico" sizes="48x48">', $html);
        $this->assertStringContainsString('<link rel="apple-touch-icon" href="http://127.0.0.1/icons/apple-touch-icon.png">', $html);
        $this->assertStringContainsString('<link rel="manifest" href="http://127.0.0.1/manifest/green.webmanifest">', $html);
    }
}

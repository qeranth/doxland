<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\PhotoSet;
use App\Core\Data\PhotoView;
use App\View\FontPreload;
use App\View\Photos;
use Illuminate\Support\Facades\File;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class Round10PagesTest extends TestCase
{
    use RendersPages;

    private const HOSTILE = '"><script>alert(1)</script><img src=x onerror=y>';

    private const SERVE = 'SSSSSSSSSSSSSSSSSSSSSS';

    private const SUBSETS = [
        'latin' => 'U+0000-00FF, U+0131, U+011E-011F, U+0130, U+015E-015F, U+0152-0153, U+02BB-02BC, U+02C6, U+02DA, U+02DC, U+2000-206F, U+20AC, U+2122, U+2190-21FF, U+2212, U+2215, U+2500-259F, U+FEFF, U+FFFD',
        'latin-ext' => 'U+0100-010F, U+0110-011D, U+0120-012F, U+0132-0151, U+0154-015D, U+0160-024F, U+0259, U+1E00-1EFF, U+20A0-20AB, U+20AD-20C0, U+2C60-2C7F, U+A720-A7FF',
        'cyrillic' => 'U+0400-052F, U+1C80-1C8F, U+2116, U+2DE0-2DFF, U+A640-A69F',
        'greek' => 'U+0370-03FF, U+1F00-1FFF',
    ];

    private static function css(string $file): string
    {
        return File::get(resource_path('css/'.$file));
    }

    private static function assertSafe(string $html): void
    {
        self::assertStringNotContainsString('<script>alert(1)', $html);
        self::assertStringNotContainsString('<img src=x', $html);
        self::assertStringNotContainsString(' style="', (string) preg_replace('/<script\b.*?<\/script>/s', '', $html));
    }

    private static function photo(int $position, int $width, int $height, string $alt = ''): PhotoView
    {
        $att = mb_str_pad(dechex($position + 10), 32, 'a');
        $sizes = [];
        foreach (['thumb' => 320, 'medium' => 800, 'display' => 1600] as $name => $box) {
            $long = max($width, $height);
            if ($name !== 'display' && $long <= $box) {
                continue;
            }
            $scale = min(1, $box / $long);
            $sizes[] = ['name' => $name, 'width' => (int) round($width * $scale), 'height' => (int) round($height * $scale), 'path' => '/i/'.self::SERVE.'/'.$name];
        }

        return new PhotoView($att, $position, PhotoSet::PUBLIC, 'public', null, $width, $height, $alt, array_column($sizes, 'name'), self::SERVE, [], $sizes);
    }

    private static function sealed(int $position): PhotoView
    {
        return new PhotoView(mb_str_pad(dechex($position + 10), 32, 'c'), $position, PhotoSet::E2E, 'public', null, null, null, '', [], null, []);
    }

    /** @param list<PhotoView> $photos */
    private function gallery(array $photos, int $lines = 4, bool $encrypted = false): string
    {
        $overrides = ['photo_count' => count($photos), 'line_count' => $lines];
        if ($encrypted) {
            $overrides += ['visibility' => 'unlisted', 'encrypted' => true, 'title' => '', 'e2e' => null, 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => []];
        }
        $paste = self::meta($overrides);

        return $this->page('/p/'.self::ID, 'paste.show', self::pasteData($paste, self::viewerOf(), $encrypted ? null : self::plainDocument(['one']), ['photos' => $photos]));
    }

    public function test_the_font_is_built_reproducibly_and_named_apart_from_its_source(): void
    {
        $dir = resource_path('fonts');
        $sums = File::get($dir.'/SHA256SUMS');
        $files = [];
        foreach (array_keys(self::SUBSETS) as $subset) {
            foreach ([400, 700] as $weight) {
                $files[] = 'doxland-mono-'.$subset.'-'.$weight.'.woff2';
            }
        }
        sort($files);
        preg_match_all('/^([0-9a-f]{64})  (\S+)$/m', $sums, $rows, PREG_SET_ORDER);
        $this->assertSame($files, array_column($rows, 2));
        foreach ($rows as [, $hash, $file]) {
            $this->assertSame($hash, hash_file('sha256', $dir.'/'.$file), $file);
            $this->assertStringStartsWith('wOF2', (string) file_get_contents($dir.'/'.$file, length: 4), $file);
            $this->assertLessThan(64 * 1024, filesize($dir.'/'.$file), $file);
        }
        $present = array_values(array_diff(scandir($dir) ?: [], ['.', '..']));
        $expected = array_merge($files, ['OFL.txt', 'SHA256SUMS', 'build-fonts.sh']);
        sort($present);
        sort($expected);
        $this->assertSame($expected, $present);
        $licence = File::get($dir.'/OFL.txt');
        $this->assertStringContainsString('SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007', $licence);
        $this->assertStringContainsString('Copyright (c) 2012 Red Hat, Inc. with Reserved Font Name Liberation.', $licence);
        $script = File::get($dir.'/build-fonts.sh');
        $this->assertStringStartsWith("#!/usr/bin/env bash\nset -euo pipefail\n", $script);
        $this->assertStringContainsString('fonttools==4.66.1 --hash=sha256:', $script);
        $this->assertStringContainsString('brotli==1.2.0 --hash=sha256:', $script);
        $this->assertStringContainsString('--require-hashes', $script);
        $this->assertStringContainsString("--name-IDs='0,1,2,3,4,5,6,13,14'", $script);
        $this->assertStringContainsString("trap 'rm -rf -- \"\$WORK\"' EXIT", $script);
    }

    public function test_the_font_rules_cover_every_subset_and_the_fallbacks_match_its_metrics(): void
    {
        $fonts = self::css('fonts.css');
        $this->assertSame(8, mb_substr_count($fonts, '@font-face {'));
        foreach (self::SUBSETS as $subset => $range) {
            foreach ([400, 700] as $weight) {
                $this->assertStringContainsString("@font-face {\n    font-family: \"Doxland Mono\";\n    font-style: normal;\n    font-weight: ".$weight.";\n    font-display: swap;\n    src: url(\"../fonts/doxland-mono-".$subset.'-'.$weight.".woff2\") format(\"woff2\");\n    unicode-range: ".$range.";\n}", $fonts);
            }
        }
        $this->assertStringNotContainsString('local(', $fonts);
        $tokens = self::css('tokens.css');
        $metrics = ['Doxland Mono Fallback' => "    size-adjust: 100%;\n    ascent-override: 83.25%;\n    descent-override: 30.03%;\n    line-gap-override: 0%;\n", 'Doxland Mono Fallback Wide' => "    size-adjust: 99.68%;\n    ascent-override: 83.52%;\n    descent-override: 30.13%;\n    line-gap-override: 0%;\n"];
        $sources = [
            'Doxland Mono Fallback' => [400 => 'local("Liberation Mono"), local("LiberationMono"), local("Cousine"), local("Droid Sans Mono"), local("DroidSansMono"), local("Noto Sans Mono"), local("NotoSansMono-Regular")', 700 => 'local("Liberation Mono Bold"), local("LiberationMono-Bold"), local("Cousine Bold"), local("Cousine-Bold"), local("Noto Sans Mono Bold"), local("NotoSansMono-Bold")'],
            'Doxland Mono Fallback Wide' => [400 => 'local("DejaVu Sans Mono"), local("DejaVuSansMono"), local("Menlo"), local("Menlo-Regular"), local("Bitstream Vera Sans Mono")', 700 => 'local("DejaVu Sans Mono Bold"), local("DejaVuSansMono-Bold"), local("Menlo Bold"), local("Menlo-Bold"), local("Bitstream Vera Sans Mono Bold")'],
        ];
        preg_match_all('/@font-face \{\n(.*?)\n\}/s', $tokens, $faces);
        $this->assertCount(6, $faces[1]);
        foreach ([400, 700] as $weight) {
            $this->assertContains("    font-family: \"Doxland Mono Fallback\";\n    font-weight: ".$weight.";\n    src: ".$sources['Doxland Mono Fallback'][$weight].";\n".mb_rtrim($metrics['Doxland Mono Fallback']), $faces[1]);
            $this->assertContains("    font-family: \"Doxland Mono Fallback Wide\";\n    font-weight: ".$weight.";\n    src: ".$sources['Doxland Mono Fallback Wide'][$weight].';', $faces[1]);
            $this->assertMatchesRegularExpression('/    font-family: "Doxland Mono Fallback Wide";\n    font-weight: '.$weight.';\n    src: [^\n]+;\n'.preg_quote($metrics['Doxland Mono Fallback Wide'], '/').'    unicode-range: U\+0000-024F, [^\n]+;/', implode("\n}\n", $faces[1]));
        }
        foreach ($faces[1] as $face) {
            $this->assertStringNotContainsString('url(', $face);
        }
        preg_match('/size-adjust: 99\.68%;[^}]*unicode-range: ([^;]+);/s', $tokens, $wide);
        foreach (self::SUBSETS as $range) {
            foreach (explode(', ', $range) as $part) {
                [$from, $to] = self::span($part);
                $this->assertTrue(self::covered($wide[1] ?? '', $from, $to), $part);
            }
        }
        foreach (['--doxland-font', '--doxland-font-ja', '--doxland-font-ko'] as $stack) {
            $this->assertMatchesRegularExpression('/^    '.$stack.': "Doxland Mono", "Doxland Mono Fallback", "Doxland Mono Fallback Wide", [^;]+, monospace;$/m', $tokens);
        }
        foreach (['tokens.css', 'base.css', 'fonts.css', 'embed.css', 'document.css'] as $sheet) {
            foreach (['Courier', 'Cutive'] as $face) {
                $this->assertStringNotContainsString($face, self::css($sheet), $sheet);
            }
        }
        $this->assertStringStartsWith("@import \"./fonts.css\";\n@import \"./tokens.css\";\n", self::css('doxland.css'));
        $this->assertStringNotContainsString('fonts.css', self::css('embed.css'));
        foreach (['morph' => '220ms', 'morph-out' => '180ms', 'pop-in' => '160ms', 'pop-out' => '120ms', 'stagger' => '30ms', 'zoom' => '300ms', 'press' => '90ms', 'sheet' => '260ms', 'flash' => '420ms'] as $token => $value) {
            $this->assertSame(1, mb_substr_count($tokens, '--doxland-'.$token.': '.$value.';'), $token);
        }
    }

    public function test_the_preload_names_the_built_latin_face_and_degrades_to_nothing_without_a_manifest(): void
    {
        $this->assertSame('resources/fonts/doxland-mono-latin-400.woff2', FontPreload::ASSET);
        $this->assertSame('', FontPreload::tag()->toHtml());
        $layout = File::get(resource_path('views/layouts/site.blade.php'));
        $this->assertLessThan((int) mb_strpos($layout, "@vite(['resources/css/doxland.css'"), (int) mb_strpos($layout, '{{ FontPreload::tag() }}'));
    }

    public function test_the_gallery_lays_out_by_count_with_exact_frames_and_true_widths(): void
    {
        $one = $this->gallery([self::photo(0, 2520, 1080, self::HOSTILE)], 12);
        self::assertSafe($one);
        $this->assertSame(1, self::nodes($one, '//ol[@data-world="public" and not(@data-unreadable) and not(@data-slots)]'));
        $this->assertSame(1, self::nodes($one, '//section[@class="ph-block" and @id="photos"]/ol[@class="ph-grid ph-n1" and @data-count="1" and @data-world="public"]/li[@class="ph-cell" and @data-pos="0"]/button[@class="ph-view" and @data-ar="2.0000"]/span[@class="ph-ph" and @aria-hidden="true"]/following-sibling::img[@width="2520" and @height="1080" and @fetchpriority="high" and @decoding="async" and not(@loading)]'));
        $this->assertSame(1, self::nodes($one, '//img[@srcset="/i/'.self::SERVE.'/thumb 320w, /i/'.self::SERVE.'/medium 800w, /i/'.self::SERVE.'/display 1600w" and @sizes="(min-width: 900px) 80ch, calc(100vw - 32px)"]'));
        $this->assertSame([self::HOSTILE], self::texts($one, '//section[@class="ph-block"]/p[@class="ph-caption" and @dir="auto"]'));
        $this->assertSame(1, self::nodes($one, '//button[@class="ph-view" and @aria-label='.self::xq(self::HOSTILE).']'));
        $tall = $this->gallery([self::photo(0, 600, 1800)], 40);
        $this->assertSame(1, self::nodes($tall, '//button[@data-ar="0.8000"]/img[not(@fetchpriority) and not(@loading)]'));
        $small = $this->gallery([self::photo(0, 300, 200)]);
        $this->assertSame(1, self::nodes($small, '//img[@srcset="/i/'.self::SERVE.'/display 300w"]'));
        $three = $this->gallery([self::photo(0, 800, 600), self::photo(1, 800, 600), self::photo(2, 800, 600)]);
        $this->assertSame(1, self::nodes($three, '//ol[@class="ph-grid ph-n3"]'));
        $this->assertSame(['(min-width: 900px) 480px, calc(66vw - 24px)', '(min-width: 900px) 240px, calc(33vw - 16px)', '(min-width: 900px) 240px, calc(33vw - 16px)'], self::texts($three, '//ol/li/button/img/@sizes'));
        $this->assertSame(0, self::nodes($three, '//button[@data-ar]'));
        $this->assertSame(0, self::nodes($three, '//p[@class="ph-caption"]'));
        $this->assertSame(['lazy'], self::texts($three, '//img/@loading'));
        $five = $this->gallery(array_map(static fn (int $i): PhotoView => self::photo($i, 640, 480), range(0, 4)));
        $this->assertSame(['(min-width: 900px) 360px, calc(50vw - 20px)', '(min-width: 900px) 360px, calc(50vw - 20px)'], array_slice(self::texts($five, '//img/@sizes'), 0, 2));
        $many = $this->gallery(array_map(static fn (int $i): PhotoView => self::photo($i, 640, 480), range(0, 11)));
        $this->assertSame(1, self::nodes($many, '//ol[@class="ph-grid ph-n12" and @data-collapsed]'));
        $this->assertSame(['[ show all 12 photos ]'], self::texts($many, '//p[@class="ph-more"]/button[@data-photos-all and @aria-controls="ph-grid"]'));
        $this->assertSame(9, self::nodes($many, '//img[@loading="lazy"]'));
        $nine = $this->gallery(array_map(static fn (int $i): PhotoView => self::photo($i, 640, 480), range(0, 8)));
        $this->assertSame(0, self::nodes($nine, '//ol[@data-collapsed] | //p[@class="ph-more"]'));
    }

    public function test_protected_slots_wait_for_the_client_and_the_locked_line_is_a_hidden_hint(): void
    {
        $html = $this->gallery([self::sealed(0), self::sealed(1), self::sealed(2), self::sealed(3)], encrypted: true);
        $this->assertSame(1, self::nodes($html, '//ol[@class="ph-grid ph-n4" and @data-world="e2e" and @data-slots="4" and @data-count="4"]'));
        $this->assertSame(4, self::nodes($html, '//li[@class="ph-cell" and @data-pos]/button[@class="ph-view" and @disabled and not(img)]/span[@class="ph-ph"]'));
        $this->assertSame(1, self::nodes($html, '//p[@class="hint ph-locked" and @data-photos-locked and @hidden]'));
        $this->assertSame(['encrypted photos. open the full link to see them.'], self::texts($html, '//p[@data-photos-locked]'));
        $this->assertSame(0, self::nodes($html, '//*[contains(@class, "ph-panel") and @data-photos-locked]'));
    }

    public function test_the_aspect_and_srcset_helpers_clamp_and_skip_repeats(): void
    {
        $this->assertSame('1.3333', Photos::aspect(4, 3));
        $this->assertSame('2.0000', Photos::aspect(2520, 1080));
        $this->assertSame('0.8000', Photos::aspect(1080, 2520));
        $this->assertNull(Photos::aspect(0, 10));
        $this->assertSame('ph-n7', Photos::countClass(7));
        $this->assertSame('ph-n1', Photos::countClass(0));
        $this->assertSame('/a 320w, /b 800w', Photos::srcset([
            ['name' => 'thumb', 'width' => 320, 'height' => 240, 'url' => '/a'],
            ['name' => 'medium', 'width' => 800, 'height' => 600, 'url' => '/b'],
            ['name' => 'display', 'width' => 800, 'height' => 600, 'url' => '/c'],
            ['name' => 'full', 'width' => 3000, 'height' => 2250, 'url' => '/d'],
        ]));
        $this->assertSame('', Photos::srcset([]));
        $this->assertSame([1, 1, 2, 2, 2, 3], array_map(Photos::firstRow(...), [0, 1, 2, 3, 5, 6]));
    }

    public function test_the_gallery_and_viewer_styles_follow_the_motion_and_touch_rules(): void
    {
        $photos = self::css('photos.css');
        foreach ([
            ".ph-view {\n    position: relative;\n    display: block;\n    inline-size: 100%;\n    aspect-ratio: 1;",
            ".ph-ph {\n    position: absolute;\n    inset: 0;\n    background-image: var(--doxland-hatch);\n}",
            ".ph-view > img {\n    position: absolute;\n    inset: 0;",
            ".ph-n1 .ph-view {\n    aspect-ratio: 4 / 3;\n    aspect-ratio: attr(data-ar type(<number>), 4 / 3);\n    max-block-size: 70svh;\n}",
            ".ph-n3 > .ph-cell:first-child {\n    grid-column: span 2;\n    grid-row: span 2;\n}",
            ".ph-n5 > .ph-cell:nth-child(-n + 2) {\n    grid-column: span 3;\n}",
            ".vw-stage * {\n    touch-action: none;\n}",
            ".vw-act .bk {\n    display: none;\n}",
            "@media (hover: none) {\n    .vw-side {\n        display: none;\n    }\n}",
        ] as $rule) {
            $this->assertStringContainsString($rule, $photos);
        }
        $this->assertStringNotContainsString('will-change', $photos);
        $this->assertStringContainsString('--doxland-hatch: repeating-linear-gradient(135deg, transparent 0 6px, var(--doxland-border) 6px 7px);', self::css('tokens.css'));
        $motion = self::css('motion.css');
        foreach (['interpolate-size', 'block-size 160ms', '::details-content {\n        block-size', 'will-change'] as $gone) {
            $this->assertStringNotContainsString($gone, $motion);
        }
        foreach ([
            ".caret {\n    display: inline-block;\n}",
            "[open] > summary .caret {\n    rotate: 180deg;\n}",
            "html[data-theme-switching] *,\nhtml[data-theme-switching] *::before,\nhtml[data-theme-switching] *::after {\n    transition: none !important;\n}",
            "html:active-view-transition-type(nav)::view-transition-old(nav-tabs),\nhtml:active-view-transition-type(nav-head)::view-transition-old(nav-main),\nhtml:active-view-transition-type(nav-head)::view-transition-old(nav-acct) {\n    animation: none;\n    opacity: 0;\n}",
            "html:active-view-transition-type(nav-head)::view-transition-old(*),\nhtml:active-view-transition-type(nav-head)::view-transition-new(*) {\n    inline-size: 100%;\n    block-size: auto;\n}",
        ] as $rule) {
            $this->assertStringContainsString($rule, $motion);
        }
    }

    public function test_the_upload_zone_replaces_the_camera_button_and_the_hint_paragraphs(): void
    {
        $form = File::get(resource_path('views/paste/partials/photos-form.blade.php'));
        $this->assertStringNotContainsString('capture=', $form);
        $this->assertStringNotContainsString('public.photos.stripped', $form);
        $this->assertStringNotContainsString('public.photos.drop_hint', $form);
        $this->assertStringContainsString('<button type="button" class="ph-zone" data-photos-add>', $form);
        $photos = self::css('photos.css');
        $this->assertStringContainsString(".ph-zone {\n    display: flex;\n    flex-direction: column;\n    justify-content: center;\n    align-items: center;\n    inline-size: 100%;\n    min-block-size: 64px;", $photos);
        $this->assertStringNotContainsString('.photos[data-dragging] .ph-zone', $photos);
    }

    /** @return array{int, int} */
    private static function span(string $range): array
    {
        $ends = explode('-', mb_substr($range, 2));

        return [(int) hexdec($ends[0]), (int) hexdec($ends[1] ?? $ends[0])];
    }

    private static function covered(string $ranges, int $from, int $to): bool
    {
        foreach (explode(', ', $ranges) as $range) {
            [$start, $end] = self::span($range);
            if ($start <= $from && $end >= $to) {
                return true;
            }
        }

        return false;
    }

    private static function xq(string $value): string
    {
        if (! str_contains($value, '"')) {
            return '"'.$value.'"';
        }
        $parts = array_map(static fn (string $part): string => '"'.$part.'"', explode('"', $value));

        return 'concat('.implode(", '\"', ", $parts).')';
    }
}

<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\DiffTable;
use App\View\DocumentView;
use Illuminate\Support\Facades\File;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\TestCase;

final class StylesheetTest extends TestCase
{
    public const OWNED = ['tokens.css', 'base.css', 'components.css', 'forms.css', 'lists.css', 'document.css', 'paste.css', 'photos.css', 'features.css', 'fun.css', 'embed.css'];

    public const ENTRY = ['fonts.css', 'tokens.css', 'base.css', 'components.css', 'motion.css', 'names.css', 'forms.css', 'lists.css', 'document.css', 'paste.css', 'photos.css', 'features.css', 'fun.css', 'social.css', 'panel.css', 'account.css', 'community.css', 'admin.css'];

    private const THEMES = ['classic', 'green', 'amber', 'ice', 'white'];

    private const CONTRAST = [
        '--doxland-text' => 9.0, '--doxland-title' => 12.0, '--doxland-meta' => 5.0, '--doxland-accent' => 7.0, '--doxland-border-strong' => 3.0,
        '--doxland-gutter' => 4.5, '--doxland-danger' => 4.5, '--doxland-success' => 4.5, '--doxland-rank-rich' => 4.5, '--doxland-rank-elite' => 4.5,
        '--doxland-code-1' => 4.5, '--doxland-code-2' => 4.5, '--doxland-code-3' => 4.5, '--doxland-code-4' => 4.5, '--doxland-code-5' => 4.5,
        '--doxland-code-6' => 4.5, '--doxland-code-7' => 4.5, '--doxland-code-8' => 4.5, '--doxland-code-9' => 4.5,
    ];

    private const TRANSITIONS = ['color', 'background-color', 'border-color', 'outline-color', 'opacity', 'transform'];

    private const SCALE = ['0', 'auto', 'var(--doxland-space-1)', 'var(--doxland-space-2)', 'var(--doxland-space-3)', 'var(--doxland-space-4)', 'var(--doxland-space-5)', 'var(--doxland-space-6)', 'var(--doxland-space-7)'];

    /** @return iterable<string, array{string}> */
    public static function sheets(): iterable
    {
        foreach (self::OWNED as $sheet) {
            yield $sheet => [$sheet];
        }
    }

    private static function css(string $file): string
    {
        return File::get(resource_path('css/'.$file));
    }

    private static function body(string $file): string
    {
        return (string) preg_replace('/^@import "\.\/[a-z]+\.css";\n/m', '', self::css($file));
    }

    /** @return list<array{selector: string, property: string, value: string}> */
    private static function declarations(string $file): array
    {
        $out = [];
        $css = (string) preg_replace('/@media[^{]+\{|@keyframes[^{]+\{/', '', self::body($file));
        preg_match_all('/([^{}]+)\{([^{}]*)\}/', $css, $blocks, PREG_SET_ORDER);
        foreach ($blocks as [, $selector, $body]) {
            foreach (explode(';', $body) as $declaration) {
                if (str_contains($declaration, ':')) {
                    [$property, $value] = explode(':', $declaration, 2);
                    $out[] = ['selector' => trim($selector), 'property' => trim($property), 'value' => trim($value)];
                }
            }
        }

        return $out;
    }

    /** @return array<string, array<string, string>> */
    private static function themes(): array
    {
        $tokens = self::css('tokens.css');
        $themes = [];
        foreach (self::THEMES as $theme) {
            $selector = $theme === 'classic' ? ":root,\n:root[data-theme=\"classic\"] {" : ':root[data-theme="'.$theme.'"] {';
            $start = mb_strpos($tokens, $selector);
            self::assertNotFalse($start, $theme);
            $block = mb_substr($tokens, $start, (int) mb_strpos($tokens, '}', $start) - $start);
            preg_match_all('/(--doxland-[a-z0-9-]+): ([^;]+);/', $block, $pairs, PREG_SET_ORDER);
            foreach ($pairs as [, $token, $value]) {
                $themes[$theme][$token] = $value;
            }
        }

        return $themes;
    }

    public function test_the_entries_import_every_partial_in_the_contract_order(): void
    {
        $this->assertSame(implode('', array_map(static fn (string $file): string => '@import "./'.$file.'";'."\n", self::ENTRY)), self::css('doxland.css'));
        $this->assertStringStartsWith("@import \"./tokens.css\";\n@import \"./base.css\";\n@import \"./components.css\";\n@import \"./document.css\";\n\n", self::css('embed.css'));
        foreach (self::ENTRY as $file) {
            $this->assertFileExists(resource_path('css/'.$file));
        }
    }

    #[DataProvider('sheets')]
    public function test_layout_uses_logical_properties_only(string $sheet): void
    {
        foreach (self::declarations($sheet) as $declaration) {
            $this->assertDoesNotMatchRegularExpression('/(^|-)(left|right|top|bottom)($|-)/', $declaration['property'], $sheet.' '.$declaration['selector']);
            $this->assertDoesNotMatchRegularExpression('/\b(left|right)\b/', $declaration['value'], $sheet.' '.$declaration['selector'].' '.$declaration['property']);
        }
    }

    #[DataProvider('sheets')]
    public function test_forbidden_decoration_never_appears_and_effects_stay_in_the_theme_tokens(string $sheet): void
    {
        $css = self::body($sheet);
        foreach (['box-shadow', 'url(', '@import', 'filter:', '@keyframes', 'animation-name'] as $forbidden) {
            $this->assertStringNotContainsString($forbidden, $css, $sheet);
        }
        $this->assertDoesNotMatchRegularExpression('/(^|[\s;{])zoom\s*:/', $css, $sheet);
        $this->assertSame($sheet === 'tokens.css' ? 6 : 0, mb_substr_count($css, '@font-face'), $sheet);
        $this->assertSame($sheet === 'base.css' ? 3 : 0, mb_substr_count($css, '!important'), $sheet);
        $this->assertSame(mb_substr_count($css, '!important'), mb_substr_count($css, 'display: none !important;'), $sheet);
        if ($sheet !== 'tokens.css') {
            $this->assertStringNotContainsString('gradient(', $css, $sheet);
            $this->assertDoesNotMatchRegularExpression('/#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color-mix)\(/', $css, $sheet.' has a colour literal');
            $this->assertDoesNotMatchRegularExpression('/^\s*--doxland-[a-z0-9-]+\s*:/m', $css, $sheet.' defines a token');
        }
        foreach (self::declarations($sheet) as $declaration) {
            $where = $sheet.' '.$declaration['selector'].' { '.$declaration['property'].': '.$declaration['value'].' }';
            if ($declaration['property'] === 'text-shadow') {
                $this->assertContains($declaration['value'], ['var(--doxland-glow)', 'none', 'inherit'], $where);
            }
            if ($declaration['property'] === 'border-radius') {
                $this->assertContains($declaration['value'], ['0', 'var(--doxland-radius)'], $where);
            }
            if ($declaration['property'] === 'transform') {
                $this->assertMatchesRegularExpression('/\Atranslate[XY]?\(-?[0-4]px\)\z/', $declaration['value'], $where);
            }
            if ($declaration['property'] === 'animation') {
                $this->assertSame('none', $declaration['value'], $where);
            }
            if ($declaration['property'] === 'scale') {
                $this->assertSame('none', $declaration['value'], $where);
            }
            $this->assertNotContains($declaration['property'], ['rotate', 'translate', 'transition-duration', 'transition-property', 'scroll-behavior', 'will-change', 'interpolate-size'], $where);
            if ($declaration['property'] === 'transition') {
                if ($declaration['value'] === 'none') {
                    continue;
                }
                $this->assertStringStartsWith(':where(', $declaration['selector'], 'a transition must have no specificity so the reduced-motion reset wins: '.$where);
                foreach (explode(',', $declaration['value']) as $part) {
                    if (preg_match('/\Aopacity var\(--doxland-(pop-in|pop-out|reduced)\) var\(--doxland-(fade|nav)-ease\)\z/', trim($part)) === 1) {
                        continue;
                    }
                    $this->assertMatchesRegularExpression('/\A([a-z-]+) var\(--doxland-ease\)\z/', trim($part), $where);
                    $this->assertContains(explode(' ', trim($part))[0], self::TRANSITIONS, $where);
                }
            }
        }
    }

    public function test_every_theme_defines_every_colour_token_and_meets_its_contrast_rule(): void
    {
        $themes = self::themes();
        $classic = array_keys($themes['classic']);
        sort($classic);
        $this->assertCount(30, $classic);
        foreach ($themes as $theme => $tokens) {
            $names = array_keys($tokens);
            sort($names);
            $this->assertSame($classic, $names, $theme);
            foreach (self::CONTRAST as $token => $minimum) {
                $ratio = self::contrast($tokens[$token], $tokens['--doxland-bg']);
                $this->assertGreaterThanOrEqual($minimum, $ratio, $theme.' '.$token.' '.round($ratio, 2));
            }
            $this->assertGreaterThanOrEqual(4.5, self::contrast($tokens['--doxland-meta'], $tokens['--doxland-head-bg']), $theme.' meta on panels');
            $this->assertGreaterThanOrEqual(12.0, self::contrast($tokens['--doxland-bg'], $tokens['--doxland-title']), $theme.' reverse video');
        }
        $this->assertSame(['none', 'none'], [$themes['classic']['--doxland-glow'], $themes['classic']['--doxland-scanlines']]);
        foreach (['green', 'amber', 'ice', 'white'] as $theme) {
            $this->assertStringStartsWith('0 0 2px rgb(', $themes[$theme]['--doxland-glow'], $theme);
            $this->assertSame('repeating-linear-gradient(to bottom, transparent 0 2px, rgb(0 0 0 / 0.12) 2px 3px)', $themes[$theme]['--doxland-scanlines'], $theme);
        }
        $this->assertSame(['#000000', '#c0c0c0', '#ffffff', '#8a8a85', '#9cb4cf'], [$themes['classic']['--doxland-bg'], $themes['classic']['--doxland-text'], $themes['classic']['--doxland-title'], $themes['classic']['--doxland-meta'], $themes['classic']['--doxland-accent']]);
    }

    public function test_glow_and_scanlines_switch_off_for_reduced_motion_more_contrast_forced_colours_and_print(): void
    {
        $tokens = self::css('tokens.css');
        foreach (['@media (prefers-reduced-motion: reduce) {', '@media (prefers-contrast: more) {', '@media (forced-colors: active) {', '@media print {'] as $query) {
            $start = mb_strpos($tokens, $query);
            $this->assertNotFalse($start, $query);
            $this->assertStringContainsString("    :root,\n    :root[data-theme] {\n        --doxland-glow: none;\n        --doxland-scanlines: none;\n    }", mb_substr($tokens, $start, 400), $query);
        }
        $this->assertStringContainsString("@media (prefers-reduced-motion: reduce) {\n    *,\n    *::before,\n    *::after {\n        transition: none;\n        animation: none;\n    }", $tokens);
        $base = self::css('base.css');
        $this->assertStringContainsString("    text-shadow: var(--doxland-glow);\n}", $base);
        $this->assertStringContainsString("body::after {\n    content: \"\";\n    position: fixed;\n    inset: 0;\n    z-index: 40;\n    pointer-events: none;\n    background-image: var(--doxland-scanlines);\n}", $base);
    }

    public function test_the_type_scale_targets_and_focus_follow_the_contract(): void
    {
        $tokens = self::css('tokens.css');
        foreach (['--doxland-fs-small: 12px;', '--doxland-fs-body: 14px;', '--doxland-fs-content: 15px;', '--doxland-fs-title: 17px;', '--doxland-fs-banner: 13px;',
            '--doxland-target-min: 24px;', '--doxland-touch: 44px;', '--doxland-read: 80ch;', '--doxland-form: 60ch;', '--doxland-ease: 120ms ease-out;'] as $token) {
            $this->assertSame(1, mb_substr_count($tokens, $token), $token);
        }
        foreach ([1 => 4, 2 => 8, 3 => 12, 4 => 16, 5 => 24, 6 => 32, 7 => 48] as $step => $pixels) {
            $this->assertSame(1, mb_substr_count($tokens, '--doxland-space-'.$step.': '.$pixels.'px;'));
        }
        $this->assertStringContainsString(":focus-visible {\n    outline: 2px solid var(--doxland-accent);\n    outline-offset: 2px;\n}", self::css('base.css'));
        $this->assertStringContainsString("    font-size: var(--doxland-fs-content);\n}", self::css('document.css'));
        foreach (['base.css', 'components.css', 'forms.css', 'paste.css', 'features.css'] as $sheet) {
            $coarse = mb_substr(self::css($sheet), (int) mb_strpos(self::css($sheet), '@media (pointer: coarse) {'));
            $this->assertStringContainsString('min-block-size: var(--doxland-touch);', $coarse, $sheet);
        }
        $this->assertStringContainsString("    min-block-size: var(--doxland-target-min);\n", self::css('components.css'));
        $this->assertStringContainsString(":is(.actions, .ways, .more, .pager, .tools) :is(a, .linkish),\n:is(.actions, .tools) > .menu > summary {\n    display: inline-block;\n    padding-block: 3px;", self::css('components.css'));
        $this->assertStringContainsString(".tabs a {\n    display: inline-block;\n    padding: 3px 1ch;", self::css('components.css'));
        $this->assertStringContainsString("    .tabs li > a {\n        display: flex;", self::css('components.css'));
    }

    #[DataProvider('sheets')]
    public function test_spacing_comes_from_the_scale_and_tokens_are_defined_before_use(string $sheet): void
    {
        preg_match_all('/^\s*(--doxland-[a-z0-9-]+):/m', self::css('tokens.css'), $defined);
        preg_match_all('/var\((--doxland-[a-z0-9-]+)\)/', self::body($sheet), $used);
        $this->assertSame([], array_values(array_diff(array_unique($used[1]), $defined[1])), $sheet);
        foreach (self::declarations($sheet) as $declaration) {
            if (preg_match('/^(margin|padding)(-(block|inline)(-(start|end))?)?$/', $declaration['property']) !== 1) {
                continue;
            }
            $value = (string) preg_replace('/calc(\((?:[^()]++|(?1))*\))/', '0', $declaration['value']);
            foreach (preg_split('/\s+/', $value) ?: [] as $part) {
                $nudge = (str_starts_with($declaration['property'], 'padding') && preg_match('/\A[2-8]px\z/', $part) === 1) || preg_match('/\A[1-6]ch\z/', $part) === 1;
                $this->assertTrue(in_array($part, self::SCALE, true) || $nudge || ($part === '-1px' && $declaration['selector'] === '.sr-only') || ($part === '-1ch' && $declaration['selector'] === '.site-head .nav-main > ul'),
                    $sheet.' '.$declaration['selector'].' { '.$declaration['property'].': '.$declaration['value'].' }');
            }
        }
    }

    public function test_the_rank_colours_belong_to_the_rank_badge_only(): void
    {
        foreach (self::OWNED as $sheet) {
            foreach (self::declarations($sheet) as $declaration) {
                if (str_contains($declaration['value'], '--doxland-rank-') && $sheet !== 'tokens.css') {
                    $this->assertContains($declaration['selector'], ['.rank-rich', '.rank-elite'], $sheet);
                }
            }
        }
    }

    public function test_every_class_is_rendered_by_a_view_a_view_class_or_the_client(): void
    {
        $sources = '';
        foreach ([...File::allFiles(app_path('View')), ...File::allFiles(resource_path('views'))] as $view) {
            $sources .= $view->getContents();
        }
        foreach (File::allFiles(resource_path('ts')) as $script) {
            if (! str_contains($script->getFilename(), '.test.')) {
                $sources .= $script->getContents();
            }
        }
        foreach (self::OWNED as $sheet) {
            preg_match_all('/\.([a-z][a-z0-9_-]*)/', (string) preg_replace(['/\{[^}]*\}/', '/@media[^{]+/'], '', self::body($sheet)), $classes);
            foreach (array_unique($classes[1]) as $class) {
                $dynamic = (str_starts_with($class, 'lv-') && str_contains($sources, 'lg-lv lv-'))
                    || (str_starts_with($class, 'd-') && (str_contains($sources, "'d-'.(") || str_contains($sources, 'd-${')))
                    || (str_starts_with($class, 'depth-') && str_contains($sources, 'depth-{{'))
                    || (str_starts_with($class, 'toast-') && str_contains($sources, 'toast-${'))
                    || (str_starts_with($class, 'outcome-') && str_contains($sources, 'outcome-'))
                    || (str_starts_with($class, 'rank-') && str_contains($sources, "'rank rank-'"))
                    || (preg_match('/\Ad[0-3]\z/', $class) === 1 && str_contains($sources, 'b-li d'))
                    || (str_starts_with($class, 't-') && str_contains($sources, "'t-'"))
                    || (preg_match('/\Aph-n[0-9]+\z/', $class) === 1 && str_contains($sources, "'ph-n'.max("))
                    || (preg_match('/\Atabs-n[0-9]+\z/', $class) === 1 && str_contains($sources, "'tabs-n'.count("));
                $this->assertTrue($dynamic || preg_match('/[\s"\'`.](?:'.preg_quote($class, '/').')[\s"\'`]/', $sources) === 1, $sheet.' styles .'.$class.' but nothing renders it');
            }
        }
        $this->assertSame([' ', '-', '+'], array_values(DiffTable::SIGNS));
        $this->assertContains('ugc', explode(' ', DocumentView::LINK_REL));
    }

    public function test_tables_with_stacked_rows_stay_tables_on_wide_screens(): void
    {
        $this->assertStringContainsString('.cards:not(table) {', self::css('forms.css'));
        $this->assertStringNotContainsString("\n.cards {", self::css('forms.css'));
    }

    public function test_hidden_wins_over_every_component_display_rule(): void
    {
        $base = self::css('base.css');
        $this->assertStringStartsWith("[hidden]:not([hidden=\"until-found\"]) {\n    display: none !important;\n}", mb_substr($base, (int) mb_strpos($base, '[hidden]:not(')));
        $this->assertStringContainsString("@media (max-width: 639.98px) {\n    .wide-only {\n        display: none !important;\n    }\n}", $base);
        $this->assertStringContainsString("@media (min-width: 640px) {\n    .phone-only {\n        display: none !important;\n    }\n}", $base);
        foreach (self::OWNED as $sheet) {
            foreach (self::declarations($sheet) as $declaration) {
                if (str_contains((string) preg_replace('/:not\([^)]*\)/', '', $declaration['selector']), '[hidden]') && $declaration['property'] === 'display') {
                    $this->assertSame('[hidden]:not([hidden="until-found"])', $declaration['selector'], $sheet.' sets display on a hidden component');
                }
            }
        }
        $this->assertStringContainsString("html {\n    background: var(--doxland-bg);\n    -webkit-text-size-adjust: 100%;\n    text-size-adjust: 100%;\n    -webkit-tap-highlight-color: transparent;\n}", $base);
    }

    public function test_colour_transitions_run_only_for_fine_pointers(): void
    {
        foreach (['base.css' => ':where(a, .linkish, .btn, input, select, textarea, summary, tbody tr) {', 'forms.css' => ':where(.select)::after {'] as $sheet => $rule) {
            $css = self::css($sheet);
            $at = mb_strpos($css, $rule);
            $this->assertNotFalse($at, $sheet);
            $this->assertStringEndsWith("@media (hover: hover) and (pointer: fine) and (prefers-reduced-motion: no-preference) {\n    ", mb_substr($css, 0, (int) $at), $sheet);
        }
        foreach (self::OWNED as $sheet) {
            foreach (self::declarations($sheet) as $declaration) {
                if ($declaration['property'] === 'transition' && preg_match('/\b(color|background-color|border-color|outline-color)\b/', $declaration['value']) === 1) {
                    $this->assertContains($declaration['selector'], [':where(a, .linkish, .btn, input, select, textarea, summary, tbody tr)', ':where(.select)::after'], $sheet);
                }
            }
        }
    }

    public function test_menus_open_in_the_flow_on_phones_and_never_cover_the_page_there(): void
    {
        $components = self::css('components.css');
        $phone = mb_substr($components, (int) mb_strpos($components, "@media (max-width: 599.98px) {\n    .menu[open]"));
        $this->assertStringStartsWith("@media (max-width: 599.98px) {\n    .menu[open] {\n        flex-basis: 100%;\n    }", $phone);
        $this->assertStringContainsString("@media (min-width: 600px) {\n    .menu-list {\n        position: absolute;", $components);
        $this->assertStringContainsString("    min-inline-size: 22ch;\n        max-inline-size: 36ch;", $components);
    }

    public function test_new_paste_keeps_its_padding_wherever_the_box_sits_so_phone_buttons_keep_their_widths(): void
    {
        $base = self::css('base.css');
        $this->assertStringStartsWith(".site-head .nav-main a[data-nav=\"new\"] {\n    padding-inline: 1ch;\n}", mb_substr($base, (int) mb_strpos($base, '.site-head .nav-main a[data-nav="new"] {')));
        $this->assertSame(0, mb_substr_count($base, 'a.primary'));
        foreach (self::declarations('base.css') as $declaration) {
            $this->assertFalse(str_contains($declaration['selector'], 'data-box') && str_starts_with($declaration['property'], 'padding'), $declaration['selector']);
        }
    }

    public function test_all_stylesheets_together_fit_the_compressed_budget(): void
    {
        $all = implode("\n", array_map(self::body(...), self::ENTRY));
        $compressed = gzencode($all, 9);
        $this->assertIsString($compressed);
        $this->assertLessThanOrEqual(28 * 1024, mb_strlen($compressed, '8bit'));
    }

    private static function contrast(string $foreground, string $background): float
    {
        $luminance = static function (string $hex): float {
            $hex = ltrim($hex, '#');
            $channels = array_map(static function (string $pair): float {
                $value = hexdec($pair) / 255;

                return $value <= 0.04045 ? $value / 12.92 : (($value + 0.055) / 1.055) ** 2.4;
            }, mb_str_split($hex, 2));

            return 0.2126 * $channels[0] + 0.7152 * $channels[1] + 0.0722 * $channels[2];
        };
        $light = max($luminance($foreground), $luminance($background));
        $dark = min($luminance($foreground), $luminance($background));

        return ($light + 0.05) / ($dark + 0.05);
    }
}

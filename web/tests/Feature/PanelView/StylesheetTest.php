<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use Illuminate\Support\Facades\File;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\TestCase;

final class StylesheetTest extends TestCase
{
    private const FILES = ['panel', 'account', 'community', 'admin'];

    private const PREFIXES = ['account' => 'acct-', 'community' => 'cm-', 'admin' => 'adm-'];

    private const SHEETS = ['social', 'panel', 'account', 'community', 'admin'];

    /** @return iterable<string, array{string}> */
    public static function files(): iterable
    {
        foreach (self::FILES as $file) {
            yield $file => [$file];
        }
    }

    /** @return iterable<string, array{string}> */
    public static function sheets(): iterable
    {
        foreach (self::SHEETS as $file) {
            yield $file => [$file];
        }
    }

    public function test_the_entry_stylesheet_imports_the_four_files_last_and_in_order(): void
    {
        preg_match_all('/@import\s+"\.\/([a-z]+)\.css";/', File::get(resource_path('css/doxland.css')), $imports);
        $this->assertSame(self::FILES, array_slice($imports[1], -4));
    }

    #[DataProvider('sheets')]
    public function test_margins_and_paddings_stay_on_the_spacing_scale(string $file): void
    {
        preg_match_all('/(?<![\w-])((?:margin|padding)(?:-[a-z]+)*)\s*:\s*([^;]+);/', $this->css($file), $declarations, PREG_SET_ORDER);
        foreach ($declarations as [, $property, $value]) {
            $value = (string) preg_replace('/calc(\((?:var\(--doxland-(?:touch|space-[1-7])\)|[0-9]+(?:px|lh)?|[\s()+*\/-])+\))/', '0', $value);
            foreach (preg_split('/\s+/', trim($value)) ?: [] as $part) {
                $cellPadding = str_starts_with($property, 'padding') && preg_match('/\A[2-6]px\z/', $part) === 1;
                $this->assertTrue(
                    $cellPadding || preg_match('/\A(?:0|auto|[1-9]ch|var\(--doxland-space-[1-7]\))\z/', $part) === 1,
                    $file.': '.$property.': '.$value.' leaves the spacing scale',
                );
            }
        }
    }

    #[DataProvider('sheets')]
    public function test_only_logical_directions_and_none_of_the_forbidden_effects_are_used(string $file): void
    {
        $css = $this->css($file);
        $this->assertDoesNotMatchRegularExpression('/(?<![\w-])(?:left|right|top|bottom)\s*:|-(?:left|right|top|bottom)\s*:|(?:text-align|float|clear)\s*:\s*(?:left|right)/', $css);
        $this->assertDoesNotMatchRegularExpression('/border-radius\s*:\s*+(?!(?:0|var\(--doxland-radius\));)|box-shadow|gradient\(|animation|@keyframes|@font-face|@import|url\(|!important|scroll-behavior/', $css);
        preg_match_all('/text-shadow\s*:\s*([^;]+);/', $css, $shadows);
        foreach ($shadows[1] as $shadow) {
            $this->assertSame('none', trim($shadow), $file.' draws a text shadow outside the themes');
        }
    }

    #[DataProvider('sheets')]
    public function test_every_colour_and_size_token_comes_from_the_token_file(string $file): void
    {
        $css = $this->css($file);
        $tokens = File::get(resource_path('css/tokens.css'));
        preg_match_all('/var\((--doxland-[a-z0-9-]+)\)/', $css, $used);
        foreach (array_unique($used[1]) as $token) {
            $this->assertStringContainsString($token.':', $tokens, $token.' is not a token');
        }
        $this->assertDoesNotMatchRegularExpression('/^\s*--[a-z0-9-]+\s*:/m', $css);
        $this->assertDoesNotMatchRegularExpression('/#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\b(?:white|black|red|green|blue|gray|grey|silver|yellow|orange)\b\s*[;)]/', $css);
    }

    #[DataProvider('sheets')]
    public function test_every_class_is_used_by_a_view_a_view_helper_or_the_client(string $file): void
    {
        $sources = '';
        foreach ([...File::allFiles(resource_path('views')), ...File::allFiles(app_path('View')), ...File::allFiles(resource_path('ts'))] as $source) {
            if (! str_contains($source->getFilename(), '.test.')) {
                $sources .= $source->getContents();
            }
        }
        preg_match_all('/\.([a-z][a-z0-9-]*)/', (string) preg_replace('/\{[^}]*\}/', '', $this->css($file)), $classes);
        foreach (array_unique($classes[1]) as $class) {
            $dynamic = preg_match('/\A(sev|prio)-/', $class) === 1 && str_contains($sources, "'".explode('-', $class)[0]."-'");
            $this->assertTrue(
                $dynamic || preg_match('/[\s"\'](?:'.preg_quote($class, '/').')[\s"\']/', $sources) === 1,
                $file.'.css styles .'.$class.' but nothing renders it',
            );
        }
    }

    #[DataProvider('files')]
    public function test_each_file_styles_only_its_own_prefix_outside_the_panel_frame(string $file): void
    {
        if (! array_key_exists($file, self::PREFIXES)) {
            $this->assertStringContainsString('.panel-tabs', $this->css($file));

            return;
        }
        preg_match_all('/(?:^|})\s*([^{}@]+)\{/', (string) preg_replace('/@media[^{]+\{/', '}', $this->css($file)), $rules);
        foreach ($rules[1] as $selectors) {
            foreach (explode(',', $selectors) as $selector) {
                $this->assertMatchesRegularExpression('/\A\.'.preg_quote(self::PREFIXES[$file], '/').'[a-z]/', trim($selector), $file.'.css: '.trim($selector));
            }
        }
    }

    public function test_every_interactive_panel_class_reaches_the_target_size_and_touch_size(): void
    {
        $css = implode("\n", array_map($this->css(...), self::FILES));
        $coarse = '';
        preg_match_all('/@media \(pointer: coarse\) \{(.*?)\n\}/s', $css, $blocks);
        $coarse = implode("\n", $blocks[1]);
        foreach (['.panel-filter a', '.panel .inline-act .linkish', '.panel .acct-line a', '.acct-ptitle a', '.cm-inbox-link', '.cm-choice', '.cm-foot a', '.cm-weeks a', '.adm-q-go a', '.adm-summary a', '.adm-choice'] as $selector) {
            $this->assertMatchesRegularExpression('/'.preg_quote($selector, '/').'[^{]*\{[^}]*min-block-size: var\(--doxland-target-min\)/', $css, $selector.' has no 24px target');
            $this->assertMatchesRegularExpression('/'.preg_quote($selector, '/').'[^{]*\{[^}]*min-block-size: var\(--doxland-touch\)/', $coarse, $selector.' has no 44px touch target');
        }
    }

    public function test_the_narrow_menu_moves_tabs_and_names_the_current_section(): void
    {
        $css = $this->css('panel');
        $this->assertMatchesRegularExpression('/@media \(max-width: 599\.98px\) \{\s*\.panel-tabs \.panel-wide,\s*\.panel-tabs \.panel-wide-text \{\s*display: none;/', $css);
        $this->assertMatchesRegularExpression('/\.panel-tabs summary\.panel-current-narrow \{\s*padding-inline: 1ch;\s*background: var\(--doxland-title\);\s*color: var\(--doxland-bg\);/', $css);
    }

    private function css(string $file): string
    {
        return File::get(resource_path('css/'.$file.'.css'));
    }
}

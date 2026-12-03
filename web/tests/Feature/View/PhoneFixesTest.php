<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\Banner;
use Illuminate\Support\Facades\Blade;
use Illuminate\Support\Facades\File;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class PhoneFixesTest extends TestCase
{
    use RendersPages;

    private static function css(string $file): string
    {
        return File::get(resource_path('css/'.$file));
    }

    private static function block(string $css, string $query): string
    {
        $start = mb_strpos($css, $query);
        self::assertNotFalse($start, $query);
        $depth = 0;
        $length = mb_strlen($css);
        for ($i = $start; $i < $length; $i++) {
            $char = mb_substr($css, $i, 1);
            if ($char === '{') {
                $depth++;
            } elseif ($char === '}' && --$depth === 0) {
                return mb_substr($css, $start, $i - $start + 1);
            }
        }
        self::fail('unclosed '.$query);
    }

    public function test_both_header_variants_carry_the_same_phone_parts(): void
    {
        $html = $this->page('/search', 'search.form', ['query' => '', 'kind' => null]);
        $this->assertSame(1, self::nodes($html, '//header[@class="site-head compact"]/a[@class="brand" and @aria-label="doxland, home"]/pre[@class="banner banner-xs" and @aria-hidden="true" and @dir="ltr"]'));
        $this->assertStringContainsString('<pre class="banner banner-xs" aria-hidden="true" dir="ltr">'.Banner::mini()->toHtml().'</pre>', $html);
        $full = view('layouts.partials.head-parts', ['headVariant' => 'full'])->render();
        $compact = view('layouts.partials.head-parts', ['headVariant' => 'compact'])->render();
        $brand = '<a class="brand" href="http://127.0.0.1" aria-label="doxland, home"><pre class="banner banner-sm" aria-hidden="true" dir="ltr">'.Banner::small()->toHtml().'</pre><pre class="banner banner-xs" aria-hidden="true" dir="ltr">'.Banner::mini()->toHtml().'</pre></a>';
        $this->assertStringStartsWith("<h1 class=\"sr-only\">doxland</h1>\n".$brand, $full);
        $this->assertStringStartsWith("<h1 class=\"sr-only\">doxland</h1>\n".$brand, $compact);
        $this->assertSame(1, mb_substr_count($full, 'banner-lg'));
        $this->assertSame(0, mb_substr_count($compact, 'banner-lg'));
        $this->assertSame(0, mb_substr_count($compact, 'tagline'));
    }

    public function test_below_640_px_every_header_is_the_same_117_px_grid(): void
    {
        $phone = self::block(self::css('base.css'), "@media (max-width: 639.98px) {\n    .site-head:is(.full, .compact) {");
        foreach ([
            ".site-head:is(.full, .compact) {\n        position: relative;\n        display: grid;\n        grid-template-columns: auto minmax(0, 1fr);\n        grid-template-areas: \"brand acct\" \"main main\";\n        align-items: center;\n        column-gap: var(--doxland-space-3);\n        row-gap: var(--doxland-space-2);\n        padding-block: var(--doxland-space-2) var(--doxland-space-3);\n        text-align: start;\n    }",
            ".site-head:is(.full, .compact) .navs {\n        display: contents;\n    }",
            ".site-head :is(.tagline, .banner-lg, .banner-sm, .acct-inbox) {\n        display: none;\n    }",
            ".site-head:is(.full, .compact) .brand {\n        grid-area: brand;\n        display: flex;\n        align-items: center;\n        min-block-size: var(--doxland-touch);\n    }",
            ".brand .banner-xs {\n        display: block;\n        font-size: var(--doxland-fs-small);\n        line-height: 14px;\n    }",
            ".site-head .nav-acct > ul > li > a,\n    .site-head .nav-acct .menu-me > summary {\n        display: flex;\n        align-items: center;\n        justify-content: flex-end;\n        min-block-size: var(--doxland-touch);\n        white-space: normal;\n    }",
            ".site-head:is(.full, .compact) .nav-main {\n        grid-area: main;",
            ".site-head .menu-me > .menu-list {\n        position: absolute;\n        inset-inline: 0;\n        inset-block-start: calc(100% + 1px);\n        z-index: 20;",
            ".site-head .menu-me .me-n {\n        display: inline;\n    }",
            ".site-head .menu-me .menu-list > .menu-inbox {\n        display: list-item;\n    }",
            ".site-head .nav-main li {\n        flex: 1 1 0;\n        min-inline-size: fit-content;\n    }",
        ] as $rule) {
            $this->assertStringContainsString($rule, $phone);
        }
        $base = self::css('base.css');
        $this->assertStringContainsString(".site-head .me-n,\n.site-head .menu-list > .menu-inbox {\n    display: none;\n}", $base);
        $this->assertStringContainsString("@media (min-width: 640px) {\n    .site-head.full .brand {\n        display: none;\n    }\n}", $base);
        $this->assertStringContainsString(".site-head {\n    position: relative;\n    border-block-end: 1px solid transparent;\n}", $base);
        $this->assertStringContainsString("header.site-head::after {\n    content: \"\";\n    position: absolute;\n    inset-inline: 0;\n    inset-block-end: -1px;\n    block-size: 1px;\n    background: var(--doxland-border);", self::css('motion.css'));
    }

    public function test_landscape_phones_keep_the_compact_header_on_every_page(): void
    {
        $base = self::css('base.css');
        $land = self::block($base, '@media (min-width: 640px) and (pointer: coarse) and (max-height: 499.98px) {');
        foreach ([
            ".site-head .acct-inbox {\n        display: none;\n    }",
            ".site-head.full .navs {\n        display: contents;\n    }",
            ".site-head.full :is(.banner-lg, .tagline) {\n        display: none;\n    }",
            ".site-head.full .brand {\n        display: flex;",
            ".site-head.full .brand .banner-sm {\n        display: inline-block;\n    }",
        ] as $rule) {
            $this->assertStringContainsString($rule, $land);
        }
        $wide = self::block($base, '@media (min-width: 900px) and (pointer: coarse) and (max-height: 499.98px) {');
        $this->assertStringContainsString('grid-template-areas: "brand main acct";', $wide);
        $tablet = self::block($base, "@media (min-width: 640px) and (max-width: 899.98px) {\n    .site-head.compact {");
        $this->assertStringContainsString(".site-head.compact {\n        display: flex;\n        flex-wrap: wrap;\n        align-items: center;\n        column-gap: 2ch;\n    }", $tablet);
    }

    public function test_the_phone_footer_is_a_start_aligned_grid_of_touch_links(): void
    {
        $base = self::css('base.css');
        $phone = self::block($base, "@media (max-width: 639.98px) {\n    .site-foot {");
        foreach ([
            ".site-foot {\n        margin-block-start: var(--doxland-space-6);\n        padding-block: var(--doxland-space-3) calc(var(--doxland-space-5) + env(safe-area-inset-bottom));\n        text-align: start;\n    }",
            ".foot-line:not(.foot-stats, .foot-prefs) {\n        display: grid;\n        grid-template-columns: repeat(3, minmax(0, 1fr));",
            ".foot-line > .foot-label {\n        grid-column: 1 / -1;",
            'padding-block: calc((var(--doxland-touch) - 1lh) / 2);',
            ".foot-prefs {\n        column-gap: 3ch;\n        row-gap: 0;\n    }",
        ] as $rule) {
            $this->assertStringContainsString($rule, $phone);
        }
        $this->assertStringNotContainsString('.foot-label::after', $base);
    }

    public function test_brackets_are_joined_to_their_words_in_every_bracketed_action(): void
    {
        $this->assertSame('<button type="submit" class="btn primary">[&nbsp;send&nbsp;]</button>', trim(Blade::render('<x-button :primary="true">send</x-button>')));
        $menu = Blade::render('<x-menu label="rank and payments"><li>x</li></x-menu>');
        $this->assertStringContainsString('<span class="bk" aria-hidden="true">[&nbsp;</span>rank and payments&nbsp;<span class="caret" aria-hidden="true">v</span><span class="bk" aria-hidden="true">&nbsp;]</span>', $menu);
        $tabs = Blade::render('<x-tabs label="t" :items="[[\'label\' => \'best this week\', \'url\' => \'/best\'], [\'label\' => \'every public paste ->\', \'url\' => \'/archive\', \'aside\' => true], [\'label\' => \'live ->\', \'url\' => \'/live\', \'aside\' => true]]" />');
        $this->assertStringContainsString('><span class="bk" aria-hidden="true">[&nbsp;</span>best this week<span class="bk" aria-hidden="true">&nbsp;]</span></a>', $tabs);
        $this->assertSame(1, self::nodes($tabs, '//nav[@class="tabs tabs-n1"]'));
        $this->assertSame(1, self::nodes($tabs, '//li[@class="tab-aside"]'));
        $this->assertSame(2, self::nodes($tabs, '//li[@class="tab-aside"]/a'));
        $views = '';
        foreach (File::allFiles(resource_path('views')) as $view) {
            $views .= $view->getContents();
        }
        $this->assertDoesNotMatchRegularExpression('/\[ \{\{|\}\} \]|\}\} v \]|>\[ <bdi>|&nbsp;v&nbsp;\]|class="when-(open|closed)"/', $views);
        $this->assertStringContainsString(':is(.actions, .ways, .more, .pager, .tools) > * {', self::css('components.css'));
        $this->assertStringContainsString(".act {\n    display: inline-block;\n    max-inline-size: 100%;\n}", self::css('components.css'));
        $this->assertStringContainsString(".card:not(:has(> .card-hint)) {\n    align-content: start;\n}", self::css('forms.css'));
        $home = File::get(resource_path('views/home.blade.php'));
        $this->assertStringContainsString("<span class=\"nowrap\">[&nbsp;{{ __('common.nav.new') }}&nbsp;]</span>", $home);
    }

    public function test_tab_rows_are_equal_boxes_and_the_aside_is_a_two_column_grid_on_phones(): void
    {
        $phone = self::block(self::css('components.css'), "@media (max-width: 639.98px) {\n    .tabs > ul {");
        foreach ([
            ".tabs > ul {\n        display: grid;\n        grid-template-columns: repeat(3, minmax(0, 1fr));",
            ".tabs-n1 > ul {\n        grid-template-columns: minmax(0, 1fr);\n    }",
            ".tabs-n2 > ul,\n    .tabs-n4 > ul {\n        grid-template-columns: repeat(2, minmax(0, 1fr));\n    }",
            ".tabs li > a .bk {\n        display: none;\n    }",
            ".tabs .tab-aside {\n        grid-column: 1 / -1;\n        display: grid;\n        grid-template-columns: repeat(2, minmax(0, 1fr));\n        justify-items: start;",
        ] as $rule) {
            $this->assertStringContainsString($rule, $phone);
        }
        $lists = self::block(self::css('lists.css'), "@media (max-width: 639.98px) {\n    .plist > li,");
        foreach ([
            ".list-foot > a:last-child {\n        margin-inline-start: auto;\n    }",
            ".plist .t {\n        display: block;\n        min-block-size: 0;\n        padding-block: calc((var(--doxland-touch) - 1lh) / 2);\n        text-align: match-parent;\n    }",
            ".plist .m > bdi,\n    .paste-meta > .seg {\n        display: inline-block;\n        max-inline-size: 100%;\n    }",
            ".staff-notes > span {\n        flex-basis: 100%;\n    }",
        ] as $rule) {
            $this->assertStringContainsString($rule, $lists);
        }
        $this->assertStringContainsString("time[tabindex] {\n    padding-block: 4px;\n}", self::css('components.css'));
    }

    public function test_touch_screens_never_zoom_into_a_form_field(): void
    {
        $coarse = self::block(self::css('forms.css'), "@media (pointer: coarse) {\n    :is(input");
        $this->assertStringContainsString(':is(input:not([type="checkbox"], [type="radio"], [type="submit"], [type="button"], [type="hidden"]), select, textarea) {'."\n        font-size: max(16px, 1em);", $coarse);
    }

    public function test_sideways_scroll_boxes_are_focusable_named_regions_with_a_cue(): void
    {
        $components = self::css('components.css');
        $this->assertStringContainsString("@media (pointer: coarse) {\n    [data-scroll-box][data-overflow]::after {\n        content: attr(data-cue) / \"\";\n        position: sticky;\n        inset-inline-start: 0;", $components);
        $this->assertDoesNotMatchRegularExpression('/^\[data-scroll-box\]/m', $components);
        $html = $this->page('/docs/api', 'docs.api', ['base' => 'http://127.0.0.1']);
        $this->assertGreaterThan(3, self::nodes($html, '//pre[@class="sample" and @data-scroll-box and @tabindex="0" and @role="region" and @aria-label="scrolls sideways" and @data-cue="<- scroll ->"]'));
        $turkish = $this->page('/docs/cli', 'docs.cli', ['base' => 'http://127.0.0.1'], locale: 'tr');
        $this->assertGreaterThan(0, self::nodes($turkish, '//pre[@data-scroll-box and @aria-label="yana kaydırılır" and @data-cue="<- kaydırın ->"]'));
    }
}

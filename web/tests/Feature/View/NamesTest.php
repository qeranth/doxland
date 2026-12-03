<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\UserRef;
use App\View\Components\Name;
use App\View\NameBudget;
use App\View\NameRef;
use App\View\NameStyles;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Blade;
use Illuminate\Support\Facades\File;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class NamesTest extends TestCase
{
    use RendersPages;

    private const THEMES = ['classic', 'green', 'amber', 'ice', 'white'];

    private const PALETTE = [
        'ember' => '#ff8a66', 'amber' => '#ffb84d', 'mint' => '#62e0b4', 'sky' => '#6cc8ff', 'iris' => '#b9a0ff', 'rose' => '#ff8ebb',
        'lemon' => '#f2e266', 'lime' => '#a8e061', 'cobalt' => '#94aaff', 'orchid' => '#e491ff', 'sand' => '#e6cc9e', 'frost' => '#bdf1ff',
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $this->app->instance('request', Request::create('http://127.0.0.1/'));
    }

    /** @param array<string, mixed> $style */
    private static function ref(string $username, ?string $rank, string $role = 'user', ?array $style = null, ?string $crew = null): UserRef
    {
        return UserRef::fromArray(['username' => $username, 'rank' => $rank, 'role' => $role, 'style' => $style, 'crew' => $crew === null ? null : ['tag' => $crew]]);
    }

    private static function render(mixed $user, string $context = 'meta', bool $link = true): string
    {
        $ref = NameRef::from($user);
        self::assertNotNull($ref);

        return Name::html($ref, $context, $link)->toHtml();
    }

    public function test_a_plain_name_keeps_the_round_six_look_with_the_rank_badge_joined_to_it(): void
    {
        $html = trim(Blade::render('<x-name :name="$n" :rank="$r" />', ['n' => 'mert_codes', 'r' => 'rich']));
        $this->assertSame('<span class="nm-wrap"><a class="nm" href="http://127.0.0.1/u/mert_codes"><bdi>mert_codes</bdi></a>&nbsp;<span class="rank rank-rich" title="rich: a paid rank with cosmetic perks and higher limits">[rich]</span></span>', $html);
        $this->assertSame('', trim(Blade::render('<x-name :name="$n" />', ['n' => '<script>alert(1)</script>'])));
        $this->assertSame('', trim(Blade::render('<x-name :name="$n" />', ['n' => null])));
        $this->assertSame([], NameRef::from(null, 'ayla_dev')?->rowClasses());
        $this->assertSame('', NameRef::rowClass(NameRef::from(null, 'ayla_dev'))->toHtml());
        $this->assertSame('', NameRef::rowClass(null)->toHtml());
    }

    public function test_paid_ranks_get_their_chosen_colour_effect_and_row_band(): void
    {
        $elite = self::ref('zoe_writes', 'elite', 'user', ['colour' => 'lagoon', 'effect' => 'shimmer'], 'ink');
        $html = self::render($elite, 'list');
        $this->assertStringStartsWith('<span class="nm-wrap"><a class="nm nm-col nm-g-lagoon nm-fx-shimmer" href="http://127.0.0.1/u/zoe_writes" data-prefetch><bdi>zoe_writes</bdi><span class="nm-x" aria-hidden="true"><span class="nm-xm"><span class="nm-xc">zoe_writes</span></span></span></a>', $html);
        $this->assertStringContainsString('&nbsp;<a class="crew-tag" href="http://127.0.0.1/crew/ink" aria-label="crew INK" dir="ltr">&lt;INK&gt;</a>&nbsp;<span class="rank rank-elite"', $html);
        $this->assertSame(['nm-row', 'nm-row-elite', 'nm-g-lagoon'], NameRef::from($elite)?->rowClasses());
        $this->assertSame(' class="nm-row nm-row-elite nm-g-lagoon"', NameRef::rowClass(NameRef::from($elite))->toHtml());
        $glow = self::render(self::ref('mert_codes', 'rich', 'user', ['colour' => null, 'effect' => 'glow']));
        $this->assertStringContainsString('<a class="nm nm-r-rich nm-fx-glow" href=', $glow);
        $glitch = self::render(self::ref('zoe_writes', 'elite', 'user', ['colour' => 'sky', 'effect' => 'glitch']));
        $this->assertStringContainsString('<a class="nm nm-col nm-c-sky nm-fx-glitch" href=', $glitch);
        $this->assertStringContainsString('<bdi>zoe_writes</bdi><span class="nm-x nm-gx" aria-hidden="true">'.str_repeat('<span>zoe_writes</span>', 8).'</span></a>', $glitch);
        $this->assertStringNotContainsString('data-n=', $glitch);
        $this->assertStringNotContainsString('nm-x', $glow);
        $this->assertStringNotContainsString('nm-x', self::render(self::ref('zoe_writes', 'elite', 'user', ['colour' => 'sky', 'effect' => 'glitch']), 'admin'));
        $this->assertSame(['nm-row', 'nm-row-rich'], NameRef::from(null, 'mert_codes', 'rich')?->rowClasses());
    }

    public function test_styles_outside_the_rank_or_the_closed_lists_fail_closed(): void
    {
        $this->assertNull(NameRef::from(['username' => 'mert_codes', 'rank' => 'rich', 'style' => ['colour' => 'frost', 'effect' => 'none']])?->colour);
        $this->assertNull(NameRef::from(['username' => 'mert_codes', 'rank' => 'rich', 'style' => ['colour' => 'sky', 'effect' => 'sparkle']])?->effect);
        $this->assertNull(NameRef::from(['username' => 'ayla_dev', 'rank' => null, 'style' => ['colour' => 'sky', 'effect' => 'glow']])?->colour);
        $odd = NameRef::from(['username' => 'zoe_writes', 'rank' => 'elite', 'style' => ['colour' => '" onmouseover="x', 'effect' => 'url(javascript:x)'], 'crew' => ['tag' => 'IN"K'], 'role' => 'superuser']);
        $this->assertNotNull($odd);
        $this->assertSame([null, null, null, 'user'], [$odd->colour, $odd->effect, $odd->crew, $odd->role]);
        $html = self::render($odd);
        $this->assertStringNotContainsString('onmouseover', $html);
        $this->assertStringNotContainsString('crew-tag', $html);
        $this->assertStringNotContainsString('style=', $html);
        $this->assertNull(NameRef::from(['username' => 'x" y', 'rank' => 'elite']));
        foreach ([...NameStyles::COLOURS, ...array_keys(NameStyles::TWO_TONES)] as $colour) {
            $this->assertTrue(NameStyles::allowed('elite', $colour, 'glitch'), $colour);
            $this->assertSame(in_array($colour, NameStyles::RICH_COLOURS, true), NameStyles::allowed('rich', $colour, 'glow'), $colour);
            $this->assertFalse(NameStyles::allowed(null, $colour, 'none'), $colour);
        }
        $this->assertFalse(NameStyles::allowed('rich', null, 'shimmer'));
        $this->assertFalse(NameStyles::allowed('elite', null, 'blink'));
    }

    public function test_staff_styles_come_only_from_the_role_and_cannot_be_chosen(): void
    {
        $admin = self::render(self::ref('qa_admin', 'elite', 'admin', ['colour' => 'sky', 'effect' => 'glow'], 'ink'));
        $this->assertStringContainsString('<a class="nm nm-staff" href="http://127.0.0.1/u/qa_admin"><bdi>qa_admin</bdi></a>', $admin);
        $this->assertStringContainsString('&nbsp;<span class="staff-tag" title="a member of the doxland staff">[admin]</span>', $admin);
        $this->assertStringContainsString('crew-tag', $admin);
        $this->assertStringContainsString('rank-elite', $admin);
        $this->assertSame([], NameRef::from(self::ref('qa_moderator', null, 'moderator'))?->rowClasses());
        $this->assertStringContainsString('[mod]', self::render(self::ref('qa_moderator', null, 'moderator')));
        foreach ([...NameStyles::COLOURS, ...array_keys(NameStyles::TWO_TONES)] as $colour) {
            foreach (NameStyles::EFFECTS as $effect) {
                $this->assertStringNotContainsString('nm-staff', self::render(['username' => 'zoe_writes', 'rank' => 'elite', 'style' => ['colour' => $colour, 'effect' => $effect]]));
            }
        }
        preg_match_all('/([^{}]+)\{[^}]*background: var\(--doxland-[a-z-]+\);/', File::get(resource_path('css/names.css')), $solid);
        $this->assertSame(['.nm-wrap > .nm.nm-staff'], array_values(array_filter(array_map(trim(...), $solid[1]), static fn (string $selector): bool => str_contains($selector, '.nm') && ! str_contains($selector, 'nm-row'))));
    }

    public function test_staff_pages_show_plain_names_with_unlinked_crew_tags(): void
    {
        $html = self::render(self::ref('zoe_writes', 'elite', 'user', ['colour' => 'sky', 'effect' => 'sparkle'], 'ink'), 'admin');
        $this->assertStringStartsWith('<span class="nm-wrap"><a class="nm" href="http://127.0.0.1/admin/users/zoe_writes"><bdi>zoe_writes</bdi></a>&nbsp;<span class="crew-tag" dir="ltr" title="crew INK">&lt;INK&gt;</span>', $html);
        $staff = self::render(self::ref('qa_admin', null, 'admin'), 'admin');
        $this->assertStringNotContainsString('nm-staff', $staff);
        $this->assertStringContainsString('[admin]', $staff);
        $inbox = self::render(self::ref('zoe_writes', 'elite', 'user', ['colour' => 'sky', 'effect' => 'none'], 'ink'), 'inbox', false);
        $this->assertStringStartsWith('<span class="nm-wrap"><span class="nm nm-col nm-c-sky"><bdi>zoe_writes</bdi></span>&nbsp;<span class="crew-tag"', $inbox);
        $this->assertStringNotContainsString('<a ', $inbox);
    }

    public function test_at_most_twelve_names_animate_on_a_page(): void
    {
        $ref = self::ref('zoe_writes', 'elite', 'user', ['colour' => 'iris', 'effect' => 'sparkle']);
        $still = 0;
        for ($i = 0; $i < 15; $i++) {
            $still += str_contains(self::render($ref), 'nm-still') ? 1 : 0;
        }
        $this->assertSame(3, $still);
        $this->assertStringNotContainsString('nm-still', self::render(self::ref('mert_codes', 'rich', 'user', ['colour' => 'sky', 'effect' => 'glow'])));
        $this->assertSame(NameBudget::LIMIT, 12);
    }

    public function test_the_palette_tokens_match_the_contract_and_pass_contrast_in_every_theme(): void
    {
        $tokens = File::get(resource_path('css/tokens.css'));
        $backgrounds = [];
        foreach (self::THEMES as $theme) {
            $selector = $theme === 'classic' ? ":root,\n:root[data-theme=\"classic\"] {" : ':root[data-theme="'.$theme.'"] {';
            $block = mb_substr($tokens, (int) mb_strpos($tokens, $selector), 2000);
            $token = static function (string $name) use ($block): string {
                self::assertSame(1, preg_match('/--doxland-'.$name.': (#[0-9a-f]{6});/', $block, $match), $name);

                return $match[1];
            };
            $backgrounds[$theme] = ['bg' => $token('bg'), 'meta' => $token('meta'), 'accent' => $token('accent')];
        }
        foreach (self::PALETTE as $code => $hex) {
            $this->assertSame(1, mb_substr_count($tokens, '--doxland-nm-'.$code.': '.$hex.';'), $code);
            $this->assertContains($code, NameStyles::COLOURS);
            foreach ($backgrounds as $theme => $colours) {
                $this->assertGreaterThanOrEqual(7.0, self::contrast($hex, $colours['bg']), $code.' on '.$theme);
                $band = self::mix($hex, $colours['bg'], 0.09);
                $this->assertGreaterThanOrEqual(4.5, self::contrast($colours['meta'], $band), $theme.' meta on the '.$code.' band');
                $this->assertGreaterThanOrEqual(7.0, self::contrast($hex, $band), $theme.' '.$code.' name on its band');
            }
        }
        foreach ($backgrounds as $theme => $colours) {
            $this->assertGreaterThanOrEqual(9.0, self::contrast($colours['bg'], $colours['accent']), $theme.' staff reverse video');
        }
        foreach (NameStyles::TWO_TONES as $code => $stops) {
            foreach ($stops as $stop) {
                $this->assertArrayHasKey($stop, self::PALETTE, $code);
            }
        }
    }

    public function test_the_name_stylesheet_follows_the_effect_rules_and_budget(): void
    {
        $css = File::get(resource_path('css/names.css'));
        $this->assertDoesNotMatchRegularExpression('/#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(/', $css);
        $this->assertStringNotContainsString('url(', $css);
        $this->assertStringNotContainsString('!important', $css);
        foreach ([...NameStyles::COLOURS] as $colour) {
            $this->assertStringContainsString('.nm-c-'.$colour.' { --nm: var(--doxland-nm-'.$colour.'); }', $css);
        }
        foreach (NameStyles::TWO_TONES as $code => [$from, $to]) {
            $this->assertStringContainsString('.nm-g-'.$code.' { --nm: var(--doxland-nm-'.$from.'); --nm2: var(--doxland-nm-'.$to.'); }', $css);
        }
        foreach (NameStyles::ANIMATED as $effect) {
            $this->assertStringContainsString('nm-fx-'.$effect, $css);
        }
        preg_match_all('/@keyframes [a-z0-9-]+ \{(.*?)\n\}/s', $css, $frames);
        $this->assertCount(7, $frames[1]);
        foreach ($frames[1] as $frame) {
            preg_match_all('/([a-z-]+):/', (string) preg_replace('/[0-9.]+%(, [0-9.]+%)*/', '', $frame), $properties);
            $this->assertSame([], array_values(array_diff(array_unique($properties[1]), ['opacity', 'transform'])));
        }
        $this->assertStringNotContainsString('background-position', $css);
        $this->assertStringNotContainsString('attr(data-n)', $css);
        $this->assertStringContainsString("@keyframes nm-sweep {\n    0% { transform: translateX(0); }\n    25%, 100% { transform: translateX(calc(200% / 3)); }\n}", $css);
        $this->assertStringContainsString("@keyframes nm-sweep-back {\n    0% { transform: translateX(0); }\n    25%, 100% { transform: translateX(-200%); }\n}", $css);
        foreach (['nm-gl-1' => ['96.25%', '97.2%'], 'nm-gl-2' => ['97.2%', '98.1%'], 'nm-gl-3' => ['98.1%', '99.05%'], 'nm-gl-4' => ['99.05%', '100%']] as $name => [$on, $off]) {
            $this->assertMatchesRegularExpression('/@keyframes '.$name.' \{\n    0% \{ opacity: 0; \}\n    '.preg_quote($on, '/').' \{ opacity: 1; \}\n    '.preg_quote($off, '/').'(, 100%)? \{ opacity: 0; \}\n\}/', $css);
        }
        $this->assertSame(8, preg_match_all('/\.nm-gx > span:nth-child\([1-8]\) \{\n    clip-path: inset\([^)]*\);\n    animation-name: nm-gl-[1-4];\n\}/', $css));
        $this->assertStringContainsString(".nm-still > .nm-x {\n    display: none;\n}", $css);
        preg_match_all('/animation: [a-z-]+ ([0-9.]+)s/', $css, $cycles);
        foreach ($cycles[1] as $seconds) {
            $this->assertGreaterThanOrEqual(4.0, (float) $seconds);
        }
        $this->assertMatchesRegularExpression('/@media \(prefers-reduced-motion: reduce\) \{\s*:root \.nm-wrap > \.nm,[^}]*animation: none;/', $css);
        $this->assertMatchesRegularExpression('/@media \(prefers-contrast: more\), \(forced-colors: active\), print \{\s*:root \.nm-wrap > \.nm \{[^}]*color: var\(--doxland-text\);[^}]*animation: none;/', $css);
        $compressed = gzencode($css, 9);
        $this->assertIsString($compressed);
        $this->assertLessThanOrEqual(4096, mb_strlen($compressed, '8bit'));
        $this->assertStringContainsString("@import \"./components.css\";\n@import \"./motion.css\";\n@import \"./names.css\";\n", File::get(resource_path('css/doxland.css')));
    }

    private static function mix(string $foreground, string $background, float $amount): string
    {
        $out = '#';
        foreach ([0, 2, 4] as $at) {
            $fg = hexdec(mb_substr(ltrim($foreground, '#'), $at, 2));
            $bg = hexdec(mb_substr(ltrim($background, '#'), $at, 2));
            $out .= sprintf('%02x', (int) round($fg * $amount + $bg * (1 - $amount)));
        }

        return $out;
    }

    private static function contrast(string $foreground, string $background): float
    {
        $luminance = static function (string $hex): float {
            $channels = array_map(static function (string $pair): float {
                $value = hexdec($pair) / 255;

                return $value <= 0.04045 ? $value / 12.92 : (($value + 0.055) / 1.055) ** 2.4;
            }, mb_str_split(ltrim($hex, '#'), 2));

            return 0.2126 * $channels[0] + 0.7152 * $channels[1] + 0.0722 * $channels[2];
        };
        $light = max($luminance($foreground), $luminance($background));
        $dark = min($luminance($foreground), $luminance($background));

        return ($light + 0.05) / ($dark + 0.05);
    }
}

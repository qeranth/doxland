<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\Format;
use App\View\Keyboard;
use App\View\Mentions;
use App\View\Reactions;
use App\View\When;
use Carbon\CarbonImmutable;
use PHPUnit\Framework\Attributes\DataProvider;
use RuntimeException;
use Tests\TestCase;

final class ViewHelpersTest extends TestCase
{
    private const NOW = '2026-11-04T12:00:00Z';

    /** @return iterable<string, array{int, string}> */
    public static function pastTimes(): iterable
    {
        yield 'seconds' => [44, 'just now'];
        yield 'first minute' => [45, '1 minute ago'];
        yield 'minutes' => [44 * 60, '44 minutes ago'];
        yield 'first hour' => [45 * 60, '1 hour ago'];
        yield 'hours' => [21 * 3600 + 1799, '21 hours ago'];
        yield 'yesterday' => [22 * 3600, 'yesterday'];
        yield 'two days' => [48 * 3600, '2 days ago'];
        yield 'six days' => [7 * 86400 - 1, '6 days ago'];
        yield 'same year' => [7 * 86400, 'Oct 28'];
        yield 'last year' => [400 * 86400, 'Sep 30, 2025'];
    }

    #[DataProvider('pastTimes')]
    public function test_past_times_read_as_plain_words_until_a_week_and_then_as_a_date(int $seconds, string $expected): void
    {
        $now = CarbonImmutable::parse(self::NOW);
        $this->assertSame($expected, When::relative($now->subSeconds($seconds), false, $now));
    }

    public function test_future_times_count_up_to_thirty_days_and_mark_themselves(): void
    {
        $now = CarbonImmutable::parse(self::NOW);
        $this->assertSame('in 1 minute', When::relative($now, true, $now));
        $this->assertSame('in 10 minutes', When::relative($now->addMinutes(10), false, $now));
        $this->assertSame('in 3 hours', When::relative($now->addHours(3), false, $now));
        $this->assertSame('in 7 days', When::relative($now->addDays(7), false, $now));
        $this->assertSame('in 30 days', When::relative($now->addDays(30), false, $now));
        $this->assertSame('Dec 5', When::relative($now->addDays(31), false, $now));
        $html = When::html($now->addHours(3), true, true, $now)->toHtml();
        $this->assertSame('<time datetime="2026-11-04T15:00:00Z" title="Nov 4, 2026, 15:00 UTC" data-when="future" tabindex="0"><span class="when">in 3 hours</span></time>', $html);
        $this->assertStringNotContainsString('tabindex', When::html($now, false, false, $now)->toHtml());
    }

    public function test_times_follow_the_interface_language_and_stay_in_utc(): void
    {
        $now = CarbonImmutable::parse(self::NOW);
        app()->setLocale('tr');
        $this->assertSame('3 saat önce', When::relative($now->subHours(3), false, $now));
        $this->assertSame('dün', When::relative($now->subHours(30), false, $now));
        $this->assertSame('4 Kas 2026, 12:00 UTC', When::exact($now));
        app()->setLocale('fa');
        $this->assertStringContainsString('۲۰۲۶', When::exact($now));
        $this->assertStringContainsString('UTC', When::exact(CarbonImmutable::parse('2026-11-04T15:30:00+03:30')));
        app()->setLocale('en');
        $this->assertSame('Nov 4, 2026, 12:00 UTC', When::exact(CarbonImmutable::parse('2026-11-04T15:30:00+03:30')));
    }

    public function test_mentions_link_only_known_names_and_escape_everything_else(): void
    {
        $html = Mentions::html('<b>hi</b> @Alice_01 and @nobody_here & @bob_2"><script>', ['alice_01', 'bob_2'])->toHtml();
        $this->assertSame('&lt;b&gt;hi&lt;/b&gt; <a class="mention" href="http://127.0.0.1/u/alice_01">@Alice_01</a> and @nobody_here &amp; <a class="mention" href="http://127.0.0.1/u/bob_2">@bob_2</a>&quot;&gt;&lt;script&gt;', $html);
        $this->assertSame('mail@alice_01.example', Mentions::html('mail@alice_01.example', ['alice_01'])->toHtml());
        $this->assertSame('&lt;i&gt; @alice_01', Mentions::html('<i> @alice_01', [])->toHtml());
        $this->assertSame('@alice_01', Mentions::html('@alice_01', ['Alice_01', 'a"b', 'x'])->toHtml());
    }

    public function test_mentions_keep_byte_offsets_right_after_multibyte_text(): void
    {
        $html = Mentions::html('çok güzel 🌧️ @alice_01 → @bob_2 ✓', ['alice_01', 'bob_2'])->toHtml();
        $this->assertSame('çok güzel 🌧️ <a class="mention" href="http://127.0.0.1/u/alice_01">@alice_01</a> → <a class="mention" href="http://127.0.0.1/u/bob_2">@bob_2</a> ✓', $html);
        $arabic = Mentions::html('مرحبا @alice_01!', ['alice_01'])->toHtml();
        $this->assertSame('مرحبا <a class="mention" href="http://127.0.0.1/u/alice_01">@alice_01</a>!', $arabic);
    }

    public function test_the_shortcut_list_parses_only_well_formed_rows(): void
    {
        $rows = Keyboard::parse('{"version":1,"rows":[{"keys":[["g","h"],["Ctrl+k"]],"scope":"everywhere","action":"home"}]}');
        $this->assertSame([['keys' => [['g', 'h'], ['Ctrl+k']], 'scope' => 'everywhere', 'action' => 'home']], $rows);
        $this->assertSame('<kbd dir="ltr">g</kbd> <kbd dir="ltr">h</kbd> or <kbd dir="ltr">Ctrl</kbd>+<kbd dir="ltr">k</kbd>', Keyboard::html($rows[0]['keys'])->toHtml());
        $this->assertSame('<kbd dir="ltr">&lt;</kbd>', Keyboard::html([['<']])->toHtml());
        $bad = [
            'not json',
            '{"version":2,"rows":[{"keys":[["g"]],"scope":"everywhere","action":"home"}]}',
            '{"version":1,"rows":[]}',
            '{"version":1,"rows":{"a":{"keys":[["g"]],"scope":"everywhere","action":"home"}}}',
            '{"version":1,"rows":[{"keys":[["g"]],"scope":"nowhere","action":"home"}]}',
            '{"version":1,"rows":[{"keys":[["g"]],"scope":"everywhere","action":"Home!"}]}',
            '{"version":1,"rows":[{"keys":[["g"]],"scope":"everywhere","action":"home"},{"keys":[["h"]],"scope":"list","action":"home"}]}',
            '{"version":1,"rows":[{"keys":[],"scope":"everywhere","action":"home"}]}',
            '{"version":1,"rows":[{"keys":[["g","h","i"]],"scope":"everywhere","action":"home"}]}',
            '{"version":1,"rows":[{"keys":[["gg"]],"scope":"everywhere","action":"home"}]}',
            '{"version":1,"rows":[{"keys":[["Super+g"]],"scope":"everywhere","action":"home"}]}',
            '{"version":1,"rows":[{"keys":[[" "]],"scope":"everywhere","action":"home"}]}',
        ];
        foreach ($bad as $json) {
            try {
                Keyboard::parse($json);
                $this->fail($json);
            } catch (RuntimeException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_the_shipped_shortcut_list_is_valid_and_every_action_has_words(): void
    {
        foreach (['en', 'tr'] as $locale) {
            app()->setLocale($locale);
            foreach (Keyboard::rows() as $row) {
                $this->assertIsString(__('public.keyboard.'.$row['action']), $locale.' '.$row['action']);
                $this->assertNotSame('public.keyboard.'.$row['action'], __('public.keyboard.'.$row['action']), $locale.' '.$row['action']);
                $this->assertNotSame('public.keyboard.scopes.'.$row['scope'], __('public.keyboard.scopes.'.$row['scope']), $locale.' '.$row['scope']);
            }
        }
    }

    /** @return iterable<string, array{int, string}> */
    public static function sizes(): iterable
    {
        yield 'empty' => [0, '0 KB'];
        yield 'tiny' => [1, '0.1 KB'];
        yield 'small' => [300, '0.3 KB'];
        yield 'whole' => [524_288, '512 KB'];
        yield 'fraction' => [1_572_864, '1.5 MB'];
        yield 'rounded' => [1_048_575, '1 MB'];
        yield 'two' => [2_097_152, '2 MB'];
    }

    #[DataProvider('sizes')]
    public function test_sizes_read_in_kb_and_mb_without_a_trailing_zero(int $bytes, string $expected): void
    {
        $this->assertSame($expected, Format::bytes($bytes));
    }

    public function test_sizes_follow_the_locale_digits(): void
    {
        app()->setLocale('tr');
        $this->assertSame('1,5 MB', Format::bytes(1_572_864));
        app()->setLocale('fa');
        $this->assertStringContainsString('۱٫۵', Format::bytes(1_572_864));
    }

    public function test_reaction_counts_keep_only_known_codes_in_order_and_label_them_in_words(): void
    {
        $this->assertSame(['plus' => 3, 'heart' => 1], Reactions::counts(['heart' => 1, 'plus' => 3, 'evil' => 9, 'wow' => 0, 'lol' => -1, 'hmm' => '2', 'ugh' => Reactions::MAX_COUNT + 1]));
        $this->assertSame(['plus', 'heart'], Reactions::mine(['heart', 'x', 'plus']));
        $this->assertSame(Reactions::FREE, Reactions::available(false));
        $this->assertSame([...Reactions::FREE, ...Reactions::PREMIUM], Reactions::available(true));
        foreach (array_keys(Reactions::GLYPHS) as $code) {
            $this->assertNotSame('public.reactions.names.'.$code, __('public.reactions.names.'.$code), $code);
        }
        $this->assertStringContainsString('2', Reactions::label('plus', 2));
    }
}

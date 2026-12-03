<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Snippet;
use Illuminate\Support\Facades\Blade;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class ListsTest extends TestCase
{
    use RendersPages;

    /** @param list<PasteMeta> $pastes */
    private function archive(array $pastes, ?string $kind = null, string $locale = 'en'): string
    {
        $filter = [['kind' => 'all', 'url' => 'http://127.0.0.1/archive', 'current' => $kind === null]];
        foreach (['text', 'code', 'log'] as $other) {
            $filter[] = ['kind' => $other, 'url' => 'http://127.0.0.1/archive/kind/'.$other, 'current' => $kind === $other];
        }

        return $this->page($kind === null ? '/archive' : '/archive/kind/'.$kind, 'archive', ['page' => new Page($pastes, null), 'isFirst' => true, 'next' => null, 'kind' => $kind, 'kindFilter' => $filter], locale: $locale);
    }

    /**
     * @param  list<PasteMeta>  $pastes
     * @param  array<string, mixed>  $props
     */
    private static function list(array $pastes, array $props = []): string
    {
        return Blade::render('<x-paste-list :pastes="$pastes" :show="$show" :numbers="$numbers" :snippets="$snippets" :peek="$peek" :numbered="$numbered" />', [
            'pastes' => $pastes, 'show' => $props['show'] ?? [], 'numbers' => $props['numbers'] ?? [], 'snippets' => $props['snippets'] ?? [],
            'peek' => $props['peek'] ?? false, 'numbered' => $props['numbered'] ?? false,
        ]);
    }

    public function test_items_have_the_title_line_and_one_muted_line_of_plain_facts(): void
    {
        $items = [
            self::meta(['id' => 'Txt000000001', 'comment_count' => 0]),
            self::meta(['id' => 'Cod000000001', 'title' => 'fn main', 'syntax' => 'rust', 'kind' => 'code', 'lang' => 'und', 'owner_id' => self::OWNER, 'owner_name' => 'zoe_writes', 'owner_rank' => 'elite', 'line_count' => 1, 'comment_count' => 1]),
            self::meta(['id' => 'Art000000001', 'title' => '', 'kind' => 'art', 'lang' => 'und', 'created_at' => '2026-10-01T00:00:00Z', 'comment_count' => 0]),
        ];
        $html = $this->page('/browse', 'browse.index', ['pastes' => $items, 'next' => null]);
        $this->assertSame(['grocery list', 'fn main', 'untitled'], self::texts($html, '//ol[@class="plist"]/li/a[@class="t" or @class="t untitled"]'));
        $this->assertSame(1, self::nodes($html, '//a[@class="t untitled" and @data-peek="Art000000001"]'));
        $this->assertSame(['anonymous 2 hours ago 4 lines', 'zoe_writes [elite] 2 hours ago 1 line 1 comment code · Rust', 'anonymous Oct 1 4 lines ascii art'], self::texts($html, '//ol[@class="plist"]/li/p[@class="m"]'));
        $this->assertSame(0, self::nodes($html, '//table'));
        $this->assertSame(['[ newest ]'], self::texts($html, '//nav[contains(@class, "tabs")]//a[@aria-current="page"]'));
        $this->assertSame(1, self::nodes($html, '//div[@class="list-foot"]/a[@href="http://127.0.0.1/feed/recent.atom" and @title="a feed for feed readers (atom)"]'));
    }

    public function test_peek_targets_appear_only_where_discovery_asks_for_them(): void
    {
        $paste = self::meta();
        $this->assertStringNotContainsString('data-peek', self::list([$paste]));
        $this->assertStringContainsString('data-peek="'.self::ID.'"', self::list([$paste], ['peek' => true]));
    }

    public function test_owner_lists_add_who_can_see_it_and_moderation_state_and_trending_numbers_rows(): void
    {
        $hidden = self::meta(['visibility' => 'unlisted', 'status' => 'hidden', 'discoverable' => false, 'reactions' => []]);
        $this->assertStringContainsString('<bdi>anyone with the link</bdi>', self::list([$hidden], ['show' => ['visibility', 'status']]));
        $this->assertStringContainsString('<bdi class="state">hidden by the moderators</bdi>', self::list([$hidden], ['show' => ['visibility', 'status']]));
        $html = self::list([self::meta()], ['numbered' => true, 'numbers' => ['rank' => [self::ID => 7], 'viewers' => [self::ID => 41]], 'show' => ['viewers', 'reactions']]);
        $this->assertSame(['7'], self::texts($html, '//ol[@class="plist numbered"]/li/span[@class="pos" and @aria-hidden="true"]'));
        $this->assertStringContainsString('<bdi>41 people</bdi>', $html);
    }

    public function test_hostile_titles_and_snippets_are_escaped_and_lose_direction_controls(): void
    {
        $items = [
            self::meta(['title' => '"><script>alert(1)</script>\' onmouseover=x']),
            self::meta(['id' => 'Bid000000001', 'title' => "evil\u{202E}gnp.exe"]),
            self::meta(['id' => 'Inv000000001', 'title' => "\u{200B}\u{2060}"]),
        ];
        $snippet = Snippet::fromJson([['t', '<b>x</b> '], ['m', 'eggs']]);
        $html = self::list($items, ['snippets' => [self::ID => $snippet]]);
        $this->assertStringNotContainsString('<script>alert', $html);
        $this->assertStringNotContainsString('<b>x</b>', $html);
        $this->assertStringContainsString('&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;&#039; onmouseover=x', $html);
        $this->assertStringContainsString('<bdi>evilgnp.exe</bdi>', $html);
        $this->assertStringNotContainsString("\u{202E}", $html);
        $this->assertStringContainsString('<a class="t untitled" href="http://127.0.0.1/p/Inv000000001" dir="auto"', $html);
        $this->assertStringContainsString('<p class="snip" dir="auto"><bdi>&lt;b&gt;x&lt;/b&gt; <mark>eggs</mark></bdi></p>', $html);
    }

    public function test_the_archive_keeps_a_table_for_wide_screens_and_list_items_for_narrow_ones(): void
    {
        $html = $this->archive([self::meta(['views' => 12345, 'comment_count' => 3])]);
        $this->assertSame(1, self::nodes($html, '//div[@class="archive-table"]//table[contains(@class, "paste-list")]'));
        $this->assertSame(['title', 'author', 'type', 'comments', 'views', 'posted'], self::texts($html, '//div[@class="archive-table"]//thead/tr/th'));
        $this->assertSame(['12345'], self::texts($html, '//td[@class="c-views num"]'));
        $this->assertSame(1, self::nodes($html, '//div[@class="archive-items"]/ol[@class="plist"]/li'));
        $this->assertSame(['[ show: everything v ]'], self::texts($html, '//div[@class="kind-filter"]/details[contains(@class, "menu")]/summary'));
        $this->assertSame(['everything'], self::texts($html, '//div[@class="kind-filter"]//a[@aria-current="page"]'));
        $empty = $this->archive([]);
        $this->assertSame(0, self::nodes($empty, '//table'));
        $this->assertSame(['there are no public pastes yet.'], self::texts($empty, '//div[@class="empty-box"]/p'));
    }

    public function test_a_filtered_archive_names_its_filter_in_turkish(): void
    {
        $html = $this->archive([self::meta(['kind' => 'log', 'lang' => 'und'])], 'log', 'tr');
        $this->assertStringContainsString('<title>tüm herkese açık paste&#039;ler: kayıt - doxland', $html);
        $this->assertSame(['[ göster: kayıt v ]'], self::texts($html, '//div[@class="kind-filter"]//summary'));
    }

    public function test_persian_pages_show_persian_digits_and_relative_times(): void
    {
        $html = $this->archive([self::meta(['views' => 9120])], locale: 'fa');
        $this->assertSame(['۹۱۲۰'], self::texts($html, '//td[@class="c-views num"]'));
        $this->assertSame(1, self::nodes($html, '//td[@class="c-created nowrap"]/time[@datetime="2026-11-04T10:00:00Z" and @data-when="past"]'));
    }
}

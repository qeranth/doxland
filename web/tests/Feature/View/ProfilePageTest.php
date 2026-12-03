<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Badge;
use App\Core\Data\Banner;
use App\Core\Data\Page;
use App\Core\Data\Profile;
use App\Core\Data\Relation;
use App\Core\Data\UserStats;
use App\Models\User;
use Carbon\CarbonImmutable;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class ProfilePageTest extends TestCase
{
    use RendersPages;

    private const MEMBER = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a77';

    private static function member(): User
    {
        $member = self::user('user', 'zoe_writes');
        $member->forceFill(['id' => self::MEMBER]);

        return $member;
    }

    /**
     * @param  array<string, mixed>  $extra
     */
    private function profile(?User $viewer = null, array $extra = [], ?string $bio = null): string
    {
        $pin = self::meta(['id' => 'Pin000000001', 'title' => '<script>alert(1)</script>', 'owner_id' => self::MEMBER, 'owner_name' => 'zoe_writes', 'discoverable' => false, 'reactions' => []]);
        $top = self::meta(['id' => 'Top000000001', 'title' => 'rain notes', 'owner_id' => self::MEMBER, 'owner_name' => 'zoe_writes', 'reactions' => ['plus' => 4]]);
        $profile = Profile::fromArray([
            'user_id' => self::MEMBER,
            'rank' => 'elite',
            'bio' => $bio === null ? null : ['text' => $bio, 'paste_id' => 'Bio000000001', 'updated_at' => '2026-11-01T10:00:00Z'],
            'pins' => [self::paste(['id' => 'Pin000000001', 'title' => '<script>alert(1)</script>', 'owner_id' => self::MEMBER, 'owner_name' => 'zoe_writes', 'owner_rank' => 'elite'])],
        ]);

        return $this->page('/u/zoe_writes', 'user.show', array_merge([
            'member' => self::member(),
            'profile' => $profile,
            'page' => new Page([$pin], null),
            'isFirst' => true,
            'next' => null,
            'stats' => new UserStats(12, 1_204, 37, 5, [0, 0, 0, 0, 0, 0, 0, 0, 1, 3, 6, 2], [$top]),
            'badges' => [new Badge('first_paste', 1, self::time()), new Badge('views_1000', 1, self::time())],
            'banner' => null,
            'relation' => null,
            'isSelf' => false,
        ], $extra), $viewer);
    }

    private static function time(): CarbonImmutable
    {
        return CarbonImmutable::parse('2026-11-01T10:00:00Z');
    }

    public function test_guests_see_the_name_the_numbers_and_a_follow_button_that_asks_them_to_sign_in(): void
    {
        $html = $this->profile();
        $this->assertSame(['zoe_writes [elite]'], self::texts($html, '//div[@class="profile-id"]/h2'));
        $this->assertSame(['joined Oct 1'], self::texts($html, '//div[@class="profile-id"]/p[@class="meta"]'));
        $this->assertSame(['[ follow ]'], self::texts($html, '//div[@class="profile-acts"]/a[contains(@class, "primary") and @href="http://127.0.0.1/login/back/u/zoe_writes"]'));
        $this->assertSame(0, self::nodes($html, '//form[contains(@action, "/follow") or contains(@action, "/block")]'));
        $this->assertSame(['12 public pastes · 1,204 views · 37 reactions', '5 followers'], self::texts($html, '//aside[@class="profile-stats"]/p'));
        $this->assertSame(2, self::nodes($html, '//aside//ul[@class="badges"]/li'));
        $this->assertSame(['report this account'], self::texts($html, '//details[contains(@class, "menu")]//a[@href="http://127.0.0.1/u/zoe_writes/report"]'));
        $this->assertSame(1, self::nodes($html, '//link[@rel="alternate" and @href="http://127.0.0.1/u/zoe_writes/feed.atom"]'));
    }

    public function test_titles_banners_and_bios_are_escaped(): void
    {
        $banner = new Banner("+--------+\n| </pre><script>x</script> |\n+--------+", 'shown');
        $html = $this->profile(extra: ['banner' => $banner], bio: "hi <b>there</b>\u{200B}\nsecond line");
        $this->assertStringNotContainsString('<script>', self::between($html, '<main', '</main>'));
        $this->assertStringContainsString('| &lt;/pre&gt;&lt;script&gt;x&lt;/script&gt; |', $html);
        $this->assertSame(1, self::nodes($html, '//pre[@class="profile-banner" and @dir="ltr" and @role="img" and @aria-label="the banner of zoe_writes"]'));
        $this->assertStringContainsString('<div class="bio" dir="auto" data-user-content>hi &lt;b&gt;there&lt;/b&gt;<span class="t-cc">[U+200B]</span>'."\n".'second line</div>', $html);
        $this->assertStringContainsString('&lt;script&gt;alert(1)&lt;/script&gt;', $html);
        $held = $this->profile(extra: ['banner' => new Banner('+--+', 'held')]);
        $this->assertSame(0, self::nodes($held, '//pre[@class="profile-banner"]'));
    }

    public function test_signed_in_readers_follow_and_unfollow_in_place_and_block_only_after_confirming(): void
    {
        $html = $this->profile(self::user(), ['relation' => new Relation(false, false)]);
        $this->assertSame(1, self::nodes($html, '//div[@data-swap]/form[@action="http://127.0.0.1/u/zoe_writes/follow" and not(@hidden)]/input[@name="_token"]'));
        $this->assertSame(1, self::nodes($html, '//div[@data-swap]/form[@action="http://127.0.0.1/u/zoe_writes/unfollow" and @hidden]//button[@aria-pressed="true"]'));
        $block = '//form[@method="post" and @action="http://127.0.0.1/u/zoe_writes/block"]';
        $this->assertSame(1, self::nodes($html, $block.'/input[@name="confirm" and @value="1"]'));
        $this->assertSame(["block zoe_writes? they won't be able to comment on your pastes, reply to you, mention you or follow you."], self::texts($html, $block.'/button[contains(@class, "danger")]/@data-confirm'));
        $following = $this->profile(self::user(), ['relation' => new Relation(true, false)]);
        $this->assertSame(1, self::nodes($following, '//div[@data-swap]/form[contains(@action, "/follow") and @hidden]'));
        $blocked = $this->profile(self::user(), ['relation' => new Relation(false, true)]);
        $this->assertSame(0, self::nodes($blocked, '//div[@data-swap]'));
        $this->assertSame(['unblock'], self::texts($blocked, '//form[@action="http://127.0.0.1/u/zoe_writes/unblock"]/button'));
    }

    public function test_the_owner_edits_the_page_and_sees_followers_as_a_link_without_report_or_block(): void
    {
        $html = $this->profile(self::member(), ['isSelf' => true]);
        $this->assertSame(['[ edit my profile page ]'], self::texts($html, '//div[@class="profile-acts"]/a[@href="http://127.0.0.1/account/showcase"]'));
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/u/zoe_writes/followers" and @data-count-of="followers"]'));
        $this->assertStringNotContainsString('/report', self::between($html, '<div class="profile-acts">', '</details>'));
        $this->assertSame(0, self::nodes($html, '//form[contains(@action, "/block") or contains(@action, "/follow")]'));
    }

    public function test_the_month_chart_and_the_most_liked_list_appear_only_with_data(): void
    {
        $html = $this->profile();
        $this->assertSame(1, self::nodes($html, '//section[@aria-labelledby="per-month"]/div[@class="chart" and @role="region"]/pre'));
        $this->assertSame(1, preg_match('#<div class="chart"[^>]*><pre>(.*?)</pre>#s', $html, $chart));
        $months = explode("\n", $chart[1] ?? '');
        $this->assertCount(12, $months);
        $this->assertStringEndsWith(' 6', $months[10]);
        $this->assertSame(['rain notes'], self::texts($html, '//section[@aria-labelledby="top"]//a[@class="t"]'));
        $quiet = $this->profile(extra: ['stats' => new UserStats(0, 0, 0, 0, array_fill(0, 12, 0), [])]);
        $this->assertSame(0, self::nodes($quiet, '//section[@aria-labelledby="per-month" or @aria-labelledby="top"]'));
    }
}

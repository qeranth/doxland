<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Core\Data\BestWeek;
use App\Core\Data\ContestSummary;
use App\Core\Data\Person;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Http;
use Tests\Feature\PanelView\Concerns\RendersPanels;
use Tests\TestCase;

final class CommunityPagesTest extends TestCase
{
    use RendersPanels;

    protected function setUp(): void
    {
        parent::setUp();
        $this->withoutVite();
        Http::fake(['*' => Http::response(['error' => ['code' => 'unavailable']], 503)]);
        $this->app->setLocale('en');
        $this->app['request']->setLaravelSession($this->app['session.store']);
        CarbonImmutable::setTestNow('2026-11-05T12:00:00Z');
        $user = new User;
        $user->forceFill(['id' => self::USER_ID, 'username' => 'ayla_dev', 'role' => 'user', 'locale' => 'en', 'created_at' => '2026-10-01T00:00:00Z']);
        $this->actingAs($user);
    }

    protected function tearDown(): void
    {
        CarbonImmutable::setTestNow();
        parent::tearDown();
    }

    public function test_the_inbox_marks_unread_rows_in_words_and_links_each_row_to_its_target(): void
    {
        $html = $this->render('community.inbox', [
            'items' => [
                self::notification(['type' => 'reply']),
                self::notification(['id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a53', 'type' => 'follow', 'paste' => null, 'comment_id' => null, 'read' => true]),
            ],
            'unreadAtLoad' => [self::NOTE_ID],
            'next' => null,
        ]);
        $this->assertSame(1, mb_substr_count($html, '<li class="cm-unread">'));
        $this->assertStringContainsString('<span class="cm-dot" aria-hidden="true">*</span><span class="sr-only">unread:</span>', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/p/Ab3dE5gH9jK1#c-'.self::COMMENT_ID.'"', $html);
        $this->assertStringContainsString('<bdi class="cm-actor"><span class="nm-wrap"><span class="nm"><bdi>mert_codes</bdi></span>&nbsp;<span class="rank rank-rich" title="rich: a paid rank with cosmetic perks and higher limits">[rich]</span></span></bdi> replied to your comment on <bdi class="cm-paste" dir="auto">grocery list</bdi>', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/u/mert_codes"><span class="cm-dot" aria-hidden="true"></span><span class="cm-text"><bdi class="cm-actor"><span class="nm-wrap"><span class="nm"><bdi>mert_codes</bdi></span>&nbsp;<span class="rank rank-rich" title="rich: a paid rank with cosmetic perks and higher limits">[rich]</span></span></bdi> started following you</span>', $html);
        $this->assertStringContainsString('action="http://127.0.0.1/inbox/read"', $html);
        $this->assertStringContainsString('[&nbsp;notification settings&nbsp;]', $html);
        $this->assertNoQueryStrings($html);
    }

    public function test_the_inbox_never_shows_a_protected_title_and_escapes_names_and_titles(): void
    {
        $html = $this->render('community.inbox', [
            'items' => [
                self::notification(['type' => 'comment', 'paste' => ['id' => 'Zz9yX8wV7uT6', 'title' => null, 'protected' => true]]),
                self::notification(['id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a53', 'type' => 'milestone', 'threshold' => 100, 'actor' => null, 'comment_id' => null, 'paste' => ['id' => 'Ab3dE5gH9jK1', 'title' => self::HOSTILE, 'protected' => false]]),
            ],
            'unreadAtLoad' => [],
            'next' => 'http://127.0.0.1/inbox/after/abc',
        ]);
        $this->assertStringContainsString('<span class="cm-paste" data-vault-paste="Zz9yX8wV7uT6">one of your encrypted pastes</span>', $html);
        $this->assertStringContainsString('<div class="acct-keyring" data-keyring-locked hidden>', $html);
        $this->assertEscaped($html);
        $this->assertStringContainsString('reached 100 views', $html);
        $this->assertStringNotContainsString('[&nbsp;mark all as read&nbsp;]', $html);
        $this->assertStringContainsString('<a href="http://127.0.0.1/inbox/after/abc" rel="next">', $html);
    }

    public function test_reaction_notifications_count_people_and_list_glyphs(): void
    {
        $html = $this->render('community.inbox', [
            'items' => [self::notification(['type' => 'reaction', 'count' => 3, 'codes' => ['plus', 'heart'], 'comment_id' => null])],
            'unreadAtLoad' => [], 'next' => null,
        ]);
        $this->assertStringContainsString('3 people reacted to <bdi class="cm-paste" dir="auto">grocery list</bdi> (+1 &lt;3)', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/p/Ab3dE5gH9jK1#reactions"', $html);
    }

    public function test_an_empty_inbox_says_what_will_appear_there(): void
    {
        $html = $this->render('community.inbox', ['items' => [], 'unreadAtLoad' => [], 'next' => null]);
        $this->assertStringContainsString(self::line('community.inbox.empty'), $html);
        $this->assertStringNotContainsString('<ol class="cm-inbox-list"', $html);
    }

    public function test_the_following_feed_distinguishes_following_nobody_from_nothing_new(): void
    {
        $none = $this->render('community.following', ['pastes' => [], 'next' => null, 'followingCount' => 0]);
        $this->assertStringContainsString(e(self::line('community.following.empty')), $none);
        $this->assertStringContainsString('[&nbsp;browse&nbsp;]', $none);
        $quiet = $this->render('community.following', ['pastes' => [], 'next' => null, 'followingCount' => 12]);
        $this->assertStringContainsString('new pastes by the 12 people you follow.', $quiet);
        $this->assertStringContainsString(self::line('community.following.nothing'), $quiet);
        $list = $this->render('community.following', ['pastes' => [self::paste(['discoverable' => true])], 'next' => null, 'followingCount' => 1]);
        $this->assertStringContainsString('new pastes by the 1 person you follow.', $list);
        $this->assertStringContainsString('data-peek="Ab3dE5gH9jK1"', $list);
        $this->assertMatchesRegularExpression('#\s+aria-current="page"\s*><span class="bk" aria-hidden="true">\[&nbsp;</span>following<span class="bk" aria-hidden="true">&nbsp;\]</span>#', $list);
    }

    public function test_best_this_week_numbers_the_list_and_offers_only_existing_weeks(): void
    {
        $best = BestWeek::fromArray([
            'week' => '2026-w45', 'state' => 'so_far', 'computed_at' => '2026-11-05T11:56:00Z',
            'items' => [['position' => 1, 'paste' => self::pasteJson(['discoverable' => true]), 'reactions' => ['plus' => 14, 'heart' => 9]]],
        ], false);
        $html = $this->render('community.best', ['best' => $best, 'week' => '2026-w45']);
        $this->assertStringContainsString('best this week', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/best/2026-w44"', $html);
        $this->assertStringNotContainsString('/best/2026-w46', $html);
        $this->assertStringContainsString('so far, updated', $html);
        $this->assertStringContainsString('+1 14  &lt;3 9', $html);
        $past = BestWeek::fromArray(['week' => '2026-w44', 'state' => 'final', 'computed_at' => null, 'items' => []], false);
        $html = $this->render('community.best', ['best' => $past, 'week' => '2026-w44']);
        $this->assertStringContainsString('best of the week', $html);
        $this->assertStringContainsString('final', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/best">[&nbsp;the week after -&gt;&nbsp;]', $html);
        $this->assertStringContainsString(self::line('community.best.empty'), $html);
    }

    public function test_the_contest_entry_phase_offers_one_primary_enter_button(): void
    {
        $contest = self::contest('entry', [self::entry([])], ['mine' => ['entry' => null, 'vote' => null, 'can_enter' => true, 'can_vote' => false, 'reason' => null]]);
        $html = $this->render('community.contest', ['contest' => $contest, 'week' => '2026-w45']);
        $this->assertStringContainsString('theme: &quot;rain&quot;', $html);
        $this->assertSame(1, self::primaryButtons($html));
        $this->assertStringContainsString('href="http://127.0.0.1/contest/2026-w45/enter">[&nbsp;enter&nbsp;]', $html);
        $this->assertStringContainsString('entries so far (1)', $html);
        $this->assertStringContainsString('<pre class="cm-art-box" dir="ltr" tabindex="0" role="region" aria-label="grocery list">', $html);
        $this->assertStringNotContainsString('vote for this', $html);
    }

    public function test_voting_shows_the_vote_buttons_your_vote_and_the_reason_you_cannot_vote(): void
    {
        $entries = [self::entry([]), self::entry(['id' => 'Zz9yX8wV7uT6', 'title' => self::HOSTILE])];
        $voted = self::contest('voting', $entries, ['mine' => ['entry' => null, 'vote' => 'Zz9yX8wV7uT6', 'can_enter' => false, 'can_vote' => true, 'reason' => null]]);
        $html = $this->render('community.contest', ['contest' => $voted, 'week' => '2026-w45']);
        $this->assertSame(1, mb_substr_count($html, '[x] your vote'));
        $this->assertSame(1, mb_substr_count($html, '[&nbsp;vote for this&nbsp;]'));
        $this->assertStringContainsString('<input type="hidden" name="entry" value="none">', $html);
        $this->assertEscaped($html);
        $blocked = self::contest('voting', $entries, ['mine' => ['entry' => null, 'vote' => null, 'can_enter' => false, 'can_vote' => false, 'reason' => 'age']]);
        $html = $this->render('community.contest', ['contest' => $blocked, 'week' => '2026-w45']);
        $this->assertStringContainsString(e(self::line('community.contest.cannot_vote.age')), $html);
        $this->assertStringNotContainsString('[&nbsp;vote for this&nbsp;]', $html);
    }

    public function test_your_own_entry_is_marked_and_never_offers_a_vote(): void
    {
        $entries = [self::entry([]), self::entry(['id' => 'Zz9yX8wV7uT6', 'title' => 'raindrops'])];
        $contest = self::contest('voting', $entries, ['mine' => ['entry' => ['paste_id' => 'Ab3dE5gH9jK1', 'state' => 'accepted'], 'vote' => null, 'can_enter' => false, 'can_vote' => true, 'reason' => null]]);
        $html = $this->render('community.contest', ['contest' => $contest, 'week' => '2026-w45']);
        $this->assertSame(1, mb_substr_count($html, self::line('community.contest.own_entry')));
        $this->assertSame(1, mb_substr_count($html, '[&nbsp;vote for this&nbsp;]'));
        $this->assertStringContainsString('aria-label="vote for raindrops"', $html);
    }

    public function test_final_results_are_ordered_by_place_with_the_winner_badge(): void
    {
        $entries = [self::entry(['id' => 'Zz9yX8wV7uT6', 'title' => 'raindrops'], 22, 2), self::entry(['title' => 'night train'], 31, 1)];
        $html = $this->render('community.contest', ['contest' => self::contest('final', $entries), 'week' => '2026-w45']);
        $this->assertLessThan(mb_strpos($html, 'raindrops'), mb_strpos($html, 'night train'));
        $this->assertStringContainsString('31 votes', $html);
        $this->assertStringContainsString('{contest winner}', $html);
        $this->assertStringContainsString('results', $html);
    }

    public function test_entering_lists_fitting_pastes_and_a_way_to_make_a_new_one(): void
    {
        $contest = self::contest('entry', [], ['mine' => ['entry' => null, 'vote' => null, 'can_enter' => true, 'can_vote' => false, 'reason' => null]]);
        $html = $this->render('community.enter', ['contest' => $contest, 'candidates' => [self::paste()], 'week' => '2026-w45']);
        $this->assertStringContainsString('<input type="radio" name="paste_id" value="Ab3dE5gH9jK1" required checked>', $html);
        $this->assertSame(1, self::primaryButtons($html));
        $this->assertStringContainsString('<input type="hidden" name="new" value="1">', $html);
        $mine = self::contest('entry', [], ['mine' => ['entry' => ['paste_id' => 'Ab3dE5gH9jK1', 'state' => 'pending'], 'vote' => null, 'can_enter' => false, 'can_vote' => false, 'reason' => null]]);
        $html = $this->render('community.enter', ['contest' => $mine, 'candidates' => [], 'week' => '2026-w45']);
        $this->assertStringContainsString('action="http://127.0.0.1/contest/2026-w45/withdraw"', $html);
        $this->assertStringContainsString(self::line('community.contest.entry_states.pending'), $html);
    }

    public function test_past_contests_name_their_winner(): void
    {
        $items = ContestSummary::listFrom([['week' => '2026-w44', 'theme' => 'night_train', 'state' => 'final', 'accepted' => 3, 'winner' => self::pasteJson(['title' => 'the 9:40'])]]);
        $html = $this->render('community.contests', ['items' => $items, 'next' => null]);
        $this->assertStringContainsString('week 44 · theme: &quot;night train&quot;', $html);
        $this->assertStringContainsString('winner: <bdi dir="auto">the 9:40</bdi>', $html);
        $this->assertStringContainsString('3 entries', $html);
    }

    public function test_follower_lists_say_they_are_private(): void
    {
        $html = $this->render('community.followers', [
            'items' => [Person::fromArray(['user_id' => self::USER_ID, 'username' => 'mert_codes', 'rank' => 'rich', 'since' => '2026-11-01T00:00:00Z'])],
            'next' => null, 'list' => 'followers',
        ]);
        $this->assertStringContainsString('your followers', $html);
        $this->assertStringContainsString(self::line('community.followers.private'), $html);
        $this->assertStringContainsString('href="http://127.0.0.1/u/mert_codes"', $html);
        $this->assertStringContainsString('[rich]', $html);
    }
}

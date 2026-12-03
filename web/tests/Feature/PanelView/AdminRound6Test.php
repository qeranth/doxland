<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\TwoFactorState;
use App\Core\Admin\Data\Flag;
use App\Core\Admin\Data\PasteDetail;
use App\Core\Admin\Data\Preview;
use App\Core\Admin\Data\Report;
use App\Core\Data\Badge;
use App\Core\Data\ContestSummary;
use App\Core\Data\ModContest;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\HtmlString;
use Tests\Feature\PanelView\Concerns\RendersPanels;
use Tests\TestCase;

final class AdminRound6Test extends TestCase
{
    use RendersPanels;

    private const REPORT = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    protected function setUp(): void
    {
        parent::setUp();
        $this->withoutVite();
        Http::fake(['*' => Http::response(['error' => ['code' => 'unavailable']], 503)]);
        $this->app->setLocale('en');
        $this->app['request']->setLaravelSession($this->app['session.store']);
        CarbonImmutable::setTestNow('2026-11-05T12:00:00Z');
    }

    protected function tearDown(): void
    {
        CarbonImmutable::setTestNow();
        parent::tearDown();
    }

    public function test_the_head_puts_four_tabs_first_and_admin_pages_in_the_menu_for_admins_only(): void
    {
        $admin = $this->render('admin.queue', ['items' => [], 'counts' => ['reports' => 2, 'flags' => 1, 'appeals' => 0, 'held' => 0], 'isAdmin' => true, 'adminCounts' => ['reports' => 2, 'flags' => 1, 'appeals' => 0, 'held' => 0]]);
        $this->assertMatchesRegularExpression('#\s+aria-current="page"\s*>\[&nbsp;to review 3&nbsp;\]</a>#', $admin);
        foreach (['pastes', 'users', 'contests'] as $tab) {
            $this->assertStringContainsString('>[&nbsp;'.$tab.'&nbsp;]</a>', $admin);
        }
        $this->assertMatchesRegularExpression('#/admin/audit"\s*>audit</a>#', $admin);
        $moderator = $this->render('admin.queue', ['items' => [], 'counts' => ['reports' => 0, 'flags' => 0, 'appeals' => 0, 'held' => 0], 'isAdmin' => false]);
        foreach (['blocklist', 'audit', 'jobs', 'payments'] as $page) {
            $this->assertStringNotContainsString('/admin/'.$page.'"', $moderator);
        }
        $this->assertStringContainsString(self::line('admin.queue.empty'), $moderator);
        $this->assertStringContainsString('>[&nbsp;to review&nbsp;]</a>', $moderator);
    }

    public function test_the_queue_lists_two_lines_and_one_action_per_item(): void
    {
        $items = [
            (object) ['kind' => 'report', 'id' => self::REPORT, 'priority' => 'high', 'reason' => 'personal_data', 'at' => CarbonImmutable::parse('2026-11-05T10:00:00Z'), 'title' => self::HOSTILE, 'reporter' => null, 'url' => 'http://127.0.0.1/admin/reports/'.self::REPORT],
            (object) ['kind' => 'flag', 'id' => self::REPORT, 'priority' => 'critical', 'reason' => 'secret_leak', 'at' => CarbonImmutable::parse('2026-11-05T09:00:00Z'), 'title' => 'deploy key', 'reporter' => null, 'url' => 'http://127.0.0.1/admin/flags/'.self::REPORT],
            (object) ['kind' => 'vote', 'id' => self::REPORT, 'priority' => 'low', 'reason' => '2026-w45', 'at' => CarbonImmutable::parse('2026-11-05T08:00:00Z'), 'title' => null, 'reporter' => null, 'url' => 'http://127.0.0.1/admin/contests/2026-w45'],
            (object) ['kind' => 'report', 'id' => self::REPORT, 'priority' => 'normal', 'reason' => 'spam', 'at' => CarbonImmutable::parse('2026-11-05T07:00:00Z'), 'title' => null, 'reporter' => 'zoe_writes', 'url' => 'http://127.0.0.1/admin/reports/'.self::REPORT],
        ];
        $html = $this->render('admin.queue', ['items' => $items, 'counts' => ['reports' => 1, 'flags' => 1, 'appeals' => 2, 'held' => 1], 'isAdmin' => false]);
        $this->assertStringContainsString('to review (5), most urgent first', $html);
        $this->assertSame(4, mb_substr_count($html, '[&nbsp;review -&gt;&nbsp;]'));
        $this->assertMatchesRegularExpression('#<p class="adm-q-about">\s*<span class="meta">reported by zoe_writes</span>#', $html);
        $this->assertStringNotContainsString('<span class="meta">· reported by zoe_writes', $html);
        $this->assertStringContainsString('[!!!]', $html);
        $this->assertStringContainsString('[####]', $html);
        $this->assertStringContainsString('reported by a guest', $html);
        $this->assertMatchesRegularExpression('#week 45\s*<span class="meta">· held vote#', $html);
        $this->assertStringContainsString('appeals (2)', $html);
        $this->assertEscaped($html);
    }

    public function test_a_report_is_decided_in_one_form_with_choices_that_fit_the_paste(): void
    {
        $html = $this->render('admin.reports.show', self::reportPage(['reason' => 'personal_data', 'details' => 'this has my phone number '.self::HOSTILE]));
        $form = $this->between($html, '<form method="post" action="http://127.0.0.1/admin/reports/'.self::REPORT.'/resolve" class="pform adm-decide">', '</form>');
        foreach (['hide', 'remove', 'nothing'] as $choice) {
            $this->assertStringContainsString('name="decision" value="'.$choice.'" required', $form);
        }
        $this->assertStringContainsString('<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>', $form);
        $this->assertStringContainsString('name="confirm" value="1" required>i checked this', $form);
        $this->assertSame(1, self::primaryButtons($html));
        $this->assertLessThan(mb_strpos($html, 'adm-decide'), mb_strpos($html, 'class="code adm-preview"'));
        $this->assertStringContainsString('what the reporter wrote:', $html);
        $this->assertEscaped($html);
        $this->assertStringContainsString('<input type="hidden" name="status" value="resolved">', $html);
        $hidden = $this->render('admin.reports.show', self::reportPage([], ['status' => 'hidden']));
        $this->assertStringNotContainsString('name="decision" value="hide"', $hidden);
        $this->assertStringContainsString('name="decision" value="remove"', $hidden);
    }

    public function test_an_encrypted_paste_without_a_key_says_why_there_is_no_preview(): void
    {
        $html = $this->render('admin.reports.show', self::reportPage([], ['encrypted' => true, 'title' => '', 'visibility' => 'unlisted', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']], null));
        $this->assertStringContainsString(e(self::line('admin.decide.no_key')), $html);
        $this->assertStringNotContainsString('adm-preview', $html);
    }

    public function test_a_closed_report_shows_its_outcome_and_no_form(): void
    {
        $html = $this->render('admin.reports.show', self::reportPage(['status' => 'dismissed', 'resolved_at' => '2026-11-04T10:00:00Z']));
        $this->assertStringNotContainsString('name="decision"', $html);
        $this->assertStringContainsString('status: <span>no action needed</span>', $html);
    }

    public function test_the_reporter_is_named_once_as_a_link_to_their_account(): void
    {
        $html = $this->render('admin.reports.show', ['reporterName' => 'zoe_<b>'] + self::reportPage(['anonymous' => false]));
        $this->assertStringContainsString('<p class="adm-reporter meta">reported by <a href="http://127.0.0.1/admin/users/zoe_%3Cb%3E">[&nbsp;zoe_&lt;b&gt;&nbsp;]</a></p>', $html);
    }

    public function test_photo_message_and_crew_reports_name_their_target_and_offer_no_paste_decision(): void
    {
        $photo = $this->render('admin.reports.show', ['reviewPhoto' => new HtmlString('{"token":"t","cap":"c"}')] + self::reportPage(['att_id' => str_repeat('ab', 16)]));
        $this->assertStringContainsString('one photo · <a href="http://127.0.0.1/admin/pastes/Ab3dE5gH9jK1">', $photo);
        $this->assertStringContainsString('<div class="adm-photo-view" data-review-photo>', $photo);
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-review-photo" nonce="[^"]*">\{"token":"t","cap":"c"\}</script>#', $photo);
        $this->assertStringNotContainsString('doxland-review-token', $photo);
        $without = $this->render('admin.reports.show', self::reportPage(['att_id' => str_repeat('ab', 16)]));
        $this->assertStringNotContainsString('data-review-photo', $without);
        $this->assertStringContainsString('href="http://127.0.0.1/admin/photos">[&nbsp;photos&nbsp;]</a>', $without);

        $message = $this->render('admin.reports.show', ['evidence' => new HtmlString('[{"seq":1,"verified":true}]')] + self::reportPage(['paste_id' => null, 'conv_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a60', 'reason' => 'harassment'], [], null));
        $this->assertStringContainsString('<ol class="dm-thread" data-dm-evidence data-verified="verified" data-unverified="could not be verified"></ol>', $message);
        $this->assertStringContainsString('id="doxland-dm-evidence"', $message);
        $this->assertSame(1, preg_match_all('#name="decision"#', $message));
        $this->assertStringContainsString('value="nothing"', $message);

        $crew = $this->render('admin.reports.show', ['crew' => ['tag' => 'ink']] + self::reportPage(['paste_id' => null, 'crew_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a61', 'reason' => 'inappropriate'], [], null));
        $this->assertStringContainsString('the crew: <a href="http://127.0.0.1/admin/crews/ink" dir="ltr">&lt;INK&gt;</a>', $crew);
        $unknown = $this->render('admin.reports.show', ['crew' => ['tag' => '<b>']] + self::reportPage(['paste_id' => null, 'crew_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a61', 'reason' => 'spam'], [], null));
        $this->assertStringContainsString('the crew: <a href="http://127.0.0.1/admin/crews">[&nbsp;crews&nbsp;]</a>', $unknown);
        $this->assertStringNotContainsString('<b>', $this->between($unknown, 'adm-summary', '</p>'));
    }

    public function test_a_warning_is_right_or_wrong_with_an_optional_hide_or_remove(): void
    {
        $html = $this->render('admin.flags.show', [
            'flag' => Flag::fromArray(self::flagJson()), 'paste' => self::paste(), 'preview' => null,
            'isAdmin' => false,
        ]);
        foreach (['hide', 'remove', 'right', 'wrong'] as $choice) {
            $this->assertStringContainsString('name="decision" value="'.$choice.'" required', $html);
        }
        $this->assertStringContainsString('the warning was right, hide the paste', $html);
        $this->assertSame(1, self::primaryButtons($html));
        $this->assertMatchesRegularExpression('#<details class="more adm-props">#', $html);
    }

    public function test_the_paste_page_shows_the_preview_then_the_actions_then_the_properties(): void
    {
        $html = $this->render('admin.pastes.show', [
            'paste' => self::paste(['discoverable' => true, 'reactions' => ['plus' => 3]]),
            'detail' => PasteDetail::fromArray(['paste' => self::pasteJson(), 'preview' => ['mode' => 'plain', 'lines' => [[['tx', 'eggs']], [['tx', 'bread']]], 'truncated' => false], 'reports' => [], 'flags' => []]),
            'comments' => [], 'announcement' => null, 'expiries' => ['1d'], 'isAdmin' => true,
        ]);
        $preview = mb_strpos($html, 'class="code"');
        $actions = mb_strpos($html, 'id="moderate"');
        $properties = mb_strpos($html, 'adm-props');
        $this->assertIsInt($preview);
        $this->assertLessThan($actions, $preview);
        $this->assertLessThan($properties, $actions);
        $this->assertStringContainsString('shown in the lists', $html);
        $this->assertStringContainsString('<span dir="ltr">+1 3</span>', $html);
        $this->assertStringContainsString('keep out of the channel and the lists', $html);
    }

    public function test_the_user_page_leads_with_identity_and_actions_and_lets_admins_take_badges_back(): void
    {
        $subject = new User;
        $subject->forceFill(['id' => self::USER_ID, 'username' => 'troll_42', 'role' => 'user', 'locale' => 'en', 'created_at' => '2026-10-01T00:00:00Z', 'last_login_at' => null, 'password_changed_at' => '2026-10-01T00:00:00Z', 'banned_at' => null]);
        $data = [
            'subject' => $subject, 'twoFactor' => TwoFactorState::Off, 'sessionCount' => 1, 'bannedBy' => null, 'logins' => [], 'pastes' => [], 'notes' => [],
            'self' => false, 'roles' => ['user', 'moderator', 'admin'], 'social' => ['followers' => 4, 'following' => 2],
            'badges' => [Badge::fromArray(['badge' => 'well_liked', 'times' => 1, 'earned_at' => '2026-11-01T00:00:00Z'])],
            'reportsAgainst' => [], 'payAccount' => null, 'telegramLink' => null, 'channelRestriction' => null,
        ];
        $admin = $this->render('admin.users.show', $data + ['isAdmin' => true]);
        $this->assertStringContainsString('4 followers · 2 following', $admin);
        $this->assertStringContainsString('action="http://127.0.0.1/admin/users/troll_42/badges/well_liked/revoke"', $admin);
        $this->assertStringContainsString('id="ban"', $admin);
        $this->assertLessThan(mb_strpos($admin, 'adm-props'), mb_strpos($admin, 'id="ban"'));
        $this->assertStringContainsString(self::line('admin.users.no_reports_against'), $admin);
        $moderator = $this->render('admin.users.show', $data + ['isAdmin' => false]);
        $this->assertStringNotContainsString('/badges/well_liked/revoke', $moderator);
    }

    public function test_contest_themes_can_be_set_only_before_a_week_starts(): void
    {
        $weeks = ContestSummary::listFrom([
            ['week' => '2026-w45', 'theme' => 'rain', 'state' => 'entry', 'accepted' => 3, 'winner' => null],
            ['week' => '2026-w46', 'theme' => 'night_train', 'state' => 'scheduled', 'accepted' => 0, 'winner' => null],
            ['week' => '2026-w44', 'theme' => 'cat', 'state' => 'final', 'accepted' => 9, 'winner' => null],
        ]);
        $html = $this->render('admin.contests.index', ['weeks' => $weeks, 'themes' => ['rain', 'night_train', 'cat'], 'isAdmin' => false]);
        $this->assertSame(1, mb_substr_count($html, '/theme" class="pform adm-theme"'));
        $this->assertStringContainsString('action="http://127.0.0.1/admin/contests/2026-w46/theme"', $html);
        $this->assertStringContainsString('<option value="night_train" selected>night train</option>', $html);
        $this->assertLessThan(mb_strpos($html, '2026-w44'), mb_strpos($html, 'past contests'));
    }

    public function test_held_votes_are_grouped_without_any_address_and_counted_or_voided_together(): void
    {
        $mod = ModContest::fromArray([
            'contest' => [
                'week' => '2026-w45', 'theme' => 'rain', 'state' => 'counting', 'opens_at' => '2026-11-02T00:00:00Z', 'entry_closes_at' => '2026-11-07T00:00:00Z',
                'voting_closes_at' => '2026-11-09T00:00:00Z', 'final_at' => '2026-11-09T12:00:00Z', 'accepted' => 1,
                'mine' => ['entry' => null, 'vote' => null, 'can_enter' => false, 'can_vote' => false, 'reason' => null],
                'entries' => [['paste' => self::pasteJson(['id' => 'Ab3dE5gH9jK1', 'owner_name' => 'mert_codes']), 'state' => 'accepted', 'head' => ['line one'], 'votes' => 4, 'place' => null]],
            ],
            'held' => [
                ['id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a60', 'voter_id' => self::USER_ID, 'username' => 'sock_1', 'paste_id' => 'Ab3dE5gH9jK1', 'group' => 1, 'cast_at' => '2026-11-08T10:00:00Z'],
                ['id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a61', 'voter_id' => self::USER_ID, 'username' => 'sock_2', 'paste_id' => 'Ab3dE5gH9jK1', 'group' => 1, 'cast_at' => '2026-11-08T10:01:00Z'],
            ],
        ]);
        $html = $this->render('admin.contests.week', ['contest' => $mod->contest, 'entries' => $mod->entries, 'held' => $mod->held, 'isAdmin' => false]);
        $this->assertSame(1, mb_substr_count($html, 'group 1'));
        $this->assertSame(2, mb_substr_count($html, 'name="votes[]"'));
        $this->assertStringContainsString('formaction="http://127.0.0.1/admin/contests/2026-w45/votes/void"', $html);
        $this->assertStringContainsString('action="http://127.0.0.1/admin/contests/2026-w45/entries/Ab3dE5gH9jK1/disqualify"', $html);
        $this->assertStringNotContainsString('ip', mb_strtolower(strip_tags($this->between($html, 'held votes', 'entries ('))));
    }

    /**
     * @param  array<string, mixed>  $report
     * @param  array<string, mixed>  $paste
     * @param  array<string, mixed>|null  $preview
     * @return array<string, mixed>
     */
    private static function reportPage(array $report = [], array $paste = [], ?array $preview = ['mode' => 'plain', 'lines' => [[['tx', 'eggs']], [['tx', 'bread']]], 'truncated' => false]): array
    {
        return [
            'report' => Report::fromArray(array_replace([
                'id' => self::REPORT, 'paste_id' => 'Ab3dE5gH9jK1', 'comment_id' => null, 'reason' => 'spam', 'details' => 'casino links', 'reporter_id' => null,
                'anonymous' => true, 'status' => 'open', 'created_at' => '2026-11-05T10:00:00Z', 'resolved_at' => null, 'resolved_by' => null, 'resolution_note' => null,
            ], $report)),
            'paste' => self::paste($paste),
            'preview' => $preview === null ? null : Preview::fromArray($preview),
            'reporterName' => null,
            'isAdmin' => false,
        ];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function flagJson(array $overrides = []): array
    {
        return array_replace([
            'id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'paste_id' => 'Ab3dE5gH9jK1', 'blob_hash' => str_repeat('ab', 32), 'flag_type' => 'secret_leak',
            'severity' => 'high', 'detector' => 'secret.aws_access_key', 'summary' => 'aws access key', 'evidence' => [], 'status' => 'open',
            'created_at' => '2026-11-05T08:41:00Z', 'resolved_at' => null, 'resolved_by' => null, 'resolution_note' => null,
        ], $overrides);
    }

    private function between(string $html, string $start, string $end): string
    {
        $from = mb_strpos($html, $start);
        $this->assertIsInt($from, $start);
        $to = mb_strpos($html, $end, $from);
        $this->assertIsInt($to, $end);

        return mb_substr($html, $from, $to - $from);
    }
}

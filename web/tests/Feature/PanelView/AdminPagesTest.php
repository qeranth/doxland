<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\AdminAudit;
use App\Auth\ClientIp;
use App\Core\Admin\Data\Job;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Route;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class AdminPagesTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const ID = 'Ab3dE5gH9jK1';

    private const REPORT = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const FLAG = '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
        ]);
    }

    public function test_the_dashboard_draws_a_text_bar_chart_for_every_group(): void
    {
        Http::fake(['http://127.0.0.1:21095/healthz' => Http::response('ok')]);
        $this->signIn($this->staff('admin', 'root_admin'));
        $html = $this->page('/admin/numbers');
        $this->assertSame(4, mb_substr_count($html, 'class="bars"'));
        $this->assertStringContainsString('<data value="48213">48,213</data>', $html);
        $this->assertStringContainsString('<a href="http://127.0.0.1/admin/reports"><data value="12">12</data></a>', $html);
        $this->assertMatchesRegularExpression('~<tr class="hot">\s*<th scope="row">open reports</th>.*?<span class="bar-fill">#{24}</span><span class="bar-track"></span>~s', $html);
        $this->assertMatchesRegularExpression('~<th scope="row">open automatic warnings</th>.*?<span class="bar-fill">#{8}</span><span class="bar-track">\.{16}</span>~s', $html);
        $this->assertStringContainsString('[&nbsp;up&nbsp;]', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/admin/blocklist"', $html);
        $this->assertNoQueryStrings($html);
    }

    public function test_the_dashboard_links_admin_only_lists_for_admins_only_and_reports_a_scanner_outage(): void
    {
        Http::fake(['http://127.0.0.1:21095/healthz' => Http::response('down', 503)]);
        $this->signIn($this->staff());
        $html = $this->page('/admin/numbers');
        $this->assertStringNotContainsString('/admin/blocklist', $html);
        $this->assertStringNotContainsString('/admin/bans', $html);
        $this->assertStringContainsString('tag-danger">[&nbsp;down&nbsp;]', $html);
        $this->assertStringContainsString('new pastes are not checked until the scanner is back', $html);
    }

    public function test_the_report_queue_is_a_stacked_table_with_a_priority_per_row(): void
    {
        Http::fake([self::CORE.'/mod/reports?*' => Http::response(['items' => [
            self::reportJson(['reason' => 'personal_data', 'details' => '<b>home address</b>']),
            self::reportJson(['id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c', 'reason' => 'spam', 'details' => '', 'comment_id' => '0199a2d0-1c3d-7e5f-8a9b-0c1d2e3f4a5b']),
        ], 'next' => str_repeat('C', 32)])]);
        $this->signIn($this->staff());
        $html = $this->page('/admin/reports');
        $this->assertStringContainsString('<table class="stack">', $html);
        $this->assertCellsAreLabelled($html, 6);
        $this->assertStringContainsString('[!!!]</span><span class="sr-only">high priority:</span> personal data', $html);
        $this->assertStringContainsString('[!..]</span><span class="sr-only">low priority:</span> spam', $html);
        $this->assertStringContainsString('&lt;b&gt;home address&lt;/b&gt;', $html);
        $this->assertStringContainsString('<span class="meta">-</span>', $html);
        $this->assertStringContainsString('[comment]', $html);
        $this->assertStringContainsString($this->t('admin.reports.priority_legend'), $html);
        $this->assertStringContainsString('aria-current="page" >[&nbsp;open&nbsp;]', $html);
        $this->assertNoQueryStrings($html);
    }

    public function test_the_report_decision_cannot_be_triggered_by_the_enter_key(): void
    {
        Http::fake([
            self::CORE.'/mod/reports/'.self::REPORT => Http::response(['report' => self::reportJson(), 'paste' => self::pasteJson()]),
            self::CORE.'/mod/pastes/'.self::ID => Http::response(['paste' => self::pasteJson(), 'preview' => ['mode' => 'plain', 'lines' => [[['tx', 'casino']]], 'truncated' => false], 'reports' => [], 'flags' => []]),
        ]);
        $this->signIn($this->staff());
        $html = $this->page('/admin/reports/'.self::REPORT);
        $form = $this->form($html, '/admin/reports/'.self::REPORT.'/resolve');
        $this->assertStringStartsWith('<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>', $this->firstControl($form));
        foreach (['hide', 'remove', 'nothing'] as $decision) {
            $this->assertStringContainsString('name="decision" value="'.$decision.'" required', $form);
        }
        $this->assertStringContainsString('name="note" maxlength="500"', $form);
        $this->assertStringContainsString('/admin/pastes/'.self::ID.'#moderate', $html);
        $this->assertStringContainsString('<input type="hidden" name="status" value="resolved">', $html);
        $this->assertStringContainsString('[&nbsp;back to open reports&nbsp;]', $html);
    }

    public function test_a_closed_report_shows_its_outcome_and_no_form(): void
    {
        Http::fake([self::CORE.'/mod/reports/'.self::REPORT => Http::response(['report' => self::reportJson(['status' => 'dismissed', 'resolved_at' => '2026-10-31T10:00:00Z', 'resolution_note' => null]), 'paste' => null])]);
        $this->signIn($this->staff());
        $html = $this->page('/admin/reports/'.self::REPORT);
        $this->assertStringNotContainsString('/resolve', $html);
        $this->assertStringContainsString($this->t('admin.common.paste_gone'), $html);
        $this->assertStringContainsString('[&nbsp;back to closed reports (no action needed)&nbsp;]', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/admin/reports/status/dismissed"', $html);
    }

    public function test_flag_evidence_counts_are_plural_aware_and_left_to_right(): void
    {
        Http::fake([
            self::CORE.'/mod/flags?*' => Http::response(['items' => [self::flagJson(['severity' => 'critical'])], 'next' => null]),
            self::CORE.'/mod/flags/'.self::FLAG => Http::response(['flag' => self::flagJson(['evidence' => [['count' => 1, 'sample' => 'a***@example.org'], ['count' => 25, 'sample' => 'b***@example.org'], ['line' => 1234, 'excerpt' => 'AKIA****']]]), 'paste' => self::pasteJson()]),
            self::CORE.'/mod/pastes/'.self::ID => Http::response(['paste' => self::pasteJson(), 'preview' => ['mode' => 'plain', 'lines' => [], 'truncated' => false], 'reports' => [], 'flags' => []]),
        ]);
        $this->signIn($this->staff());
        $list = $this->page('/admin/flags');
        $this->assertStringContainsString('[####]</span> critical', $list);
        $this->assertCellsAreLabelled($list, 7);
        $html = $this->page('/admin/flags/'.self::FLAG);
        $this->assertStringContainsString('>1 time</th>', $html);
        $this->assertStringContainsString('>25 times</th>', $html);
        $this->assertStringContainsString('>line 1,234</th>', $html);
        $this->assertStringContainsString('<td dir="ltr"><code>AKIA****</code></td>', $html);
        $this->assertStringContainsString('[###.]</span> high', $html);
        $this->assertStringContainsString('name="decision" value="right" required', $html);
        $this->assertStringContainsString('name="decision" value="wrong" required', $html);
    }

    public function test_paste_moderation_guards_every_destructive_action(): void
    {
        $this->fakeDetail(self::pasteJson());
        $this->signIn($this->staff('admin', 'root_admin'));
        $html = $this->page('/admin/pastes/'.self::ID);
        $this->assertStringContainsString('<fieldset class="zone" id="moderate">', $html);
        $this->assertStringContainsString('<fieldset class="zone zone-danger">', $html);
        foreach (['/admin/pastes/'.self::ID.'/hide', '/admin/pastes/'.self::ID.'/purge'] as $action) {
            $form = $this->form($html, $action);
            $this->assertStringStartsWith('<button type="submit" class="sr-only" disabled', $this->firstControl($form));
            $this->assertStringContainsString('name="reason" required maxlength="500"', $form);
            $this->assertStringContainsString('name="confirm" value="1" required', $form);
        }
        foreach (['hide', 'remove', 'purge', 'block', 'ban'] as $action) {
            $this->assertStringContainsString('data-confirm="'.e($this->t('admin.pastes.confirm_'.$action, ['id' => self::ID])).'"', $html);
        }
        $this->assertStringNotContainsString('formaction="http://127.0.0.1/admin/pastes/'.self::ID.'/restore"', $html);
        $this->assertStringContainsString('<select id="expires" name="expires"', $html);
        $this->assertStringContainsString($this->t('admin.common.reauth_hint'), $html);
        $this->assertStringContainsString('data-confirm="'.e($this->t('admin.pastes.comment_delete_confirm', ['author' => 'bob_02'])).'"', $html);
        $this->assertStringContainsString('aria-label="reason for moderating the comment by bob_02"', $html);
        $this->assertNoQueryStrings($html);
    }

    public function test_moderators_see_moderation_but_no_admin_actions(): void
    {
        $this->fakeDetail(self::pasteJson(['status' => 'hidden']));
        $this->signIn($this->staff());
        $html = $this->page('/admin/pastes/'.self::ID);
        $this->assertStringContainsString('<fieldset class="zone" id="moderate">', $html);
        $this->assertStringNotContainsString('zone-danger', $html);
        $this->assertStringNotContainsString('/purge', $html);
        $this->assertStringContainsString('/admin/pastes/'.self::ID.'/restore', $html);
        $this->assertStringNotContainsString('/admin/pastes/'.self::ID.'/hide', $html);
    }

    public function test_a_pinned_paste_can_be_unpinned_even_when_it_is_no_longer_public(): void
    {
        $this->fakeDetail(self::pasteJson(['pinned' => true, 'visibility' => 'unlisted']));
        $this->signIn($this->staff());
        $html = $this->page('/admin/pastes/'.self::ID);
        $this->assertStringContainsString('action="http://127.0.0.1/admin/pastes/'.self::ID.'/unpin"', $html);
        $this->assertStringContainsString('[pinned]', $html);
    }

    public function test_a_deleted_paste_names_its_tombstone_and_offers_nothing(): void
    {
        $this->fakeDetail(self::pasteJson(['status' => 'deleted', 'tombstone_reason' => 'owner', 'blob_hash' => null, 'has_creator_ip' => false]), null);
        $this->signIn($this->staff('admin', 'root_admin'));
        $html = $this->page('/admin/pastes/'.self::ID);
        $this->assertStringContainsString('deleted by its author', $html);
        $this->assertStringContainsString($this->t('admin.pastes.deleted_hint'), $html);
        $this->assertStringContainsString($this->t('admin.pastes.preview_none'), $html);
        $this->assertStringNotContainsString('<fieldset', $html);
        $this->assertStringNotContainsString('/purge', $html);
    }

    public function test_the_paste_list_tags_properties_and_labels_cells(): void
    {
        Http::fake([self::CORE.'/mod/pastes?*' => Http::response(['items' => [self::pasteJson(['encrypted' => true, 'status' => 'removed'])], 'next' => null])]);
        $this->signIn($this->staff());
        $html = $this->page('/admin/pastes');
        $this->assertCellsAreLabelled($html, 9);
        $this->assertStringContainsString('[encrypted]', $html);
        $this->assertStringContainsString('state-removed tag-danger', $html);
        $this->assertStringContainsString('<th scope="col" class="shrink">type</th>', $html);
        $this->assertMatchesRegularExpression('#data-label="type"><span class="v">\s*<span class="meta">-</span>#', $html);
    }

    public function test_user_detail_charts_sign_in_attempts_and_guards_bans_and_roles(): void
    {
        Http::fake([
            self::CORE.'/users/*/pastes*' => Http::response(['items' => [], 'next' => null]),
            self::CORE.'/mod/notes?*' => Http::response(['items' => [], 'next' => null]),
        ]);
        $user = $this->makeUser();
        foreach (['success', 'success', 'success', 'success', 'bad_credentials'] as $outcome) {
            DB::insert("INSERT INTO login_attempts (username, user_id, ip_hash, outcome) VALUES ('alice_01', ?, decode(?, 'hex'), ?)", [$user->id, str_repeat('ab', 16), $outcome]);
        }
        $this->signIn($this->staff('admin', 'root_admin'));
        $html = $this->page('/admin/users/alice_01');
        $this->assertMatchesRegularExpression('~<th scope="row">signed in</th>\s*<td class="num"><data value="4">4</data></td>\s*<td class="bar" aria-hidden="true"><span class="bar-fill">#{24}</span>~', $html);
        $this->assertMatchesRegularExpression('~<tr class="hot">\s*<th scope="row">wrong password</th>.*?<span class="bar-fill">#{6}</span>~s', $html);
        $ban = $this->form($html, '/admin/users/alice_01/ban');
        $this->assertStringContainsString('name="confirm" value="1" required', $ban);
        $this->assertStringContainsString('data-confirm="'.e($this->t('admin.users.ban_confirm', ['username' => 'alice_01'])).'"', $ban);
        $role = $this->form($html, '/admin/users/alice_01/role');
        $this->assertStringContainsString('name="confirm" value="1" required', $role);
        $this->assertStringContainsString('<option value="user" selected>', $role);
    }

    public function test_user_detail_without_attempts_says_so(): void
    {
        Http::fake([
            self::CORE.'/users/*/pastes*' => Http::response(['items' => [], 'next' => null]),
            self::CORE.'/mod/notes?*' => Http::response(['items' => [], 'next' => null]),
        ]);
        $this->makeUser();
        $this->signIn($this->staff());
        $html = $this->page('/admin/users/alice_01');
        $this->assertStringContainsString($this->t('admin.users.no_logins'), $html);
        $this->assertStringNotContainsString('/ban"', $html);
    }

    public function test_the_audit_log_checks_every_link_it_shows(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        $audit = app(AdminAudit::class);
        foreach (['Ab3dE5gH9jK1', 'Ab3dE5gH9jK2', 'Ab3dE5gH9jK3'] as $target) {
            $audit->append($admin, 'admin.paste.hide', 'paste', $target, ['reason' => 'spam'], ClientIp::hashOf('127.0.0.1'));
        }
        $this->signIn($admin);
        $html = $this->page('/admin/audit');
        $this->assertStringContainsString('all 3 links to the previous entries match.', $html);
        $this->assertStringContainsString($this->t('admin.audit.not_verified'), $html);
        $this->assertStringNotContainsString('class="broken"', $html);
        $this->assertSame(3, mb_substr_count($html, '<tr class="sub">'));
        $this->assertCellsAreLabelled($html, 6);
    }

    public function test_the_audit_log_points_at_a_link_that_does_not_match(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        app(AdminAudit::class)->append($admin, 'admin.paste.hide', 'paste', self::ID, [], ClientIp::hashOf('127.0.0.1'));
        DB::insert(
            "INSERT INTO admin_audit (at, actor_id, actor_username, action, target_type, target_id, details, ip_hash, prev_hash, hash) VALUES (now(), ?, 'root_admin', 'admin.paste.pin', 'paste', ?, '{}', decode(?, 'hex'), decode(?, 'hex'), decode(?, 'hex'))",
            [$admin->id, self::ID, str_repeat('00', 16), str_repeat('ab', 32), str_repeat('cd', 32)],
        );
        $this->signIn($admin);
        $html = $this->page('/admin/audit');
        $seq = (int) $this->dbValue('SELECT max(seq) FROM admin_audit');
        $this->assertStringContainsString('[&nbsp;broken&nbsp;]</span> the link to the previous entry does not match at seq '.$seq.'.', $html);
        $this->assertStringContainsString('<tbody class="broken">', $html);
        $this->assertStringContainsString('title="'.$this->t('admin.audit.row_broken').'">[!]', $html);
    }

    public function test_the_core_audit_log_checks_the_links_core_returns(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        $entry = static fn (int $seq, string $prev, string $hash): array => [
            'seq' => $seq, 'at' => '2026-10-31T09:00:00.123456Z', 'actor_id' => $admin->id, 'actor_name' => 'root_admin', 'actor_role' => 'admin',
            'action' => 'paste.hide', 'target_type' => 'paste', 'target_id' => self::ID, 'reason' => 'spam <i>', 'details' => ['note' => 'x'],
            'prev_hash' => $prev, 'hash' => $hash,
        ];
        Http::fake([self::CORE.'/mod/audit?*' => Http::response(['items' => [
            $entry(3, str_repeat('2', 64), str_repeat('3', 64)),
            $entry(2, str_repeat('9', 64), str_repeat('2', 64)),
            $entry(1, str_repeat('0', 64), str_repeat('1', 64)),
        ], 'next_before' => null])]);
        $this->signIn($admin);
        $html = $this->page('/admin/audit/core');
        $this->assertStringContainsString('does not match at seq 2.', $html);
        $this->assertSame(1, mb_substr_count($html, '<tbody class="broken">'));
        $this->assertStringContainsString('spam &lt;i&gt;', $html);
        $this->assertStringContainsString('note=&quot;x&quot;', $html);
        $this->assertStringContainsString('title="2026-10-31T09:00:00.123456Z"', $html);
    }

    public function test_row_actions_on_bans_and_the_blocklist_need_a_reason_and_a_confirmation(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        $hash = str_repeat('cd', 32);
        Http::fake([
            self::CORE.'/mod/blocklist?*' => Http::response(['items' => [['id' => '0199a2f5-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'kind' => 'exact', 'hash' => $hash, 'reason' => 'known dox', 'source_paste' => null, 'created_by' => $admin->id, 'created_at' => '2026-10-31T09:00:00Z']], 'next' => null]),
            self::CORE.'/mod/bans?*' => Http::response(['items' => [['id' => '0199a2f6-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'kind' => 'ip', 'subject' => str_repeat('ef', 16), 'reason' => 'spam', 'created_by' => $admin->id, 'created_at' => '2026-10-31T09:00:00Z', 'expires_at' => null, 'lifted_at' => null, 'lifted_by' => null]], 'next' => null]),
        ]);
        $this->signIn($admin);
        $blocklist = $this->page('/admin/blocklist');
        $this->assertStringContainsString('aria-label="reason for removing cdcdcdcdcdcd"', $blocklist);
        $this->assertStringContainsString('data-confirm="remove cdcdcdcdcdcd from the blocklist?"', $blocklist);
        $this->assertStringContainsString('<fieldset class="zone zone-danger">', $blocklist);
        $this->assertCellsAreLabelled($blocklist, 6);
        $bans = $this->page('/admin/bans');
        $this->assertStringContainsString('<code dir="ltr" title="'.str_repeat('ef', 16).'">efefefefefef…</code>', $bans);
        $this->assertStringContainsString('aria-label="reason for lifting the ban on efefefefefef"', $bans);
        $this->assertStringContainsString('tag-danger">no expiry', $bans);
        foreach ([$blocklist, $bans] as $html) {
            $this->assertMatchesRegularExpression('#<form method="post" action="[^"]+" class="inline-act">.*?name="reason" size="14" required maxlength="500".*?name="confirm" value="1" required#s', $html);
        }
    }

    public function test_right_to_left_pages_keep_ids_hashes_and_code_left_to_right(): void
    {
        $this->fakeDetail(self::pasteJson(), ['mode' => 'plain', 'lines' => [[['tx', 'echo hi']]], 'truncated' => false]);
        $admin = $this->staff('admin', 'root_admin');
        User::query()->whereKey($admin->id)->update(['locale' => 'ar']);
        $this->signIn($admin->refresh());
        $html = $this->page('/admin/pastes/'.self::ID);
        $this->assertStringContainsString('<html lang="ar" dir="rtl" data-theme="classic" ', $html);
        $scrollLabel = __('common.scroll.label', [], 'ar');
        $scrollCue = __('common.scroll.cue', [], 'ar');
        $this->assertIsString($scrollLabel);
        $this->assertIsString($scrollCue);
        $this->assertStringContainsString('<div class="code" dir="ltr" data-scroll-box tabindex="0" role="region" aria-label="'.e($scrollLabel).'" data-cue="'.e($scrollCue).'">', $html);
        $this->assertStringContainsString('<code class="clip" dir="ltr" title="'.str_repeat('ab', 32).'">', $html);
        $this->assertStringNotContainsString('admin.pastes.', $html);
    }

    public function test_the_jobs_page_lists_dead_jobs_with_a_guarded_retry(): void
    {
        $this->ensureJobRoutes();
        $this->signIn($this->staff('admin', 'root_admin'));
        $html = view('admin.jobs', [
            'state' => 'dead',
            'jobs' => [
                new Job(42, 'blobs.gc', 'dead', 8, 8, CarbonImmutable::parse('2026-10-31T09:00:00Z'), 'lease_expired', CarbonImmutable::parse('2026-10-31T08:00:00Z'), CarbonImmutable::parse('2026-10-31T09:30:00Z')),
                new Job(43, 'views.flush', 'dead', 3, 8, CarbonImmutable::parse('2026-10-31T09:00:00Z'), 'store_<unavailable>', CarbonImmutable::parse('2026-10-31T08:00:00Z'), null),
            ],
            'next' => null,
            'adminCounts' => null,
            'isAdmin' => true,
            'errors' => new ViewErrorBag,
        ])->render();
        $this->assertStringContainsString('<code>blobs.gc</code>', $html);
        $this->assertStringContainsString('tag-danger">8 / 8', $html);
        $this->assertStringContainsString($this->t('admin.jobs.errors.lease_expired'), $html);
        $this->assertStringContainsString('<code>store_&lt;unavailable&gt;</code>', $html);
        $this->assertStringContainsString('data-confirm="retry job 42 (blobs.gc)?"', $html);
        $this->assertMatchesRegularExpression('#action="[^"]+/admin/jobs/42/retry" class="inline-act">.*?name="confirm" value="1" required#s', $html);
        $this->assertCellsAreLabelled($html, 7);

        $queued = view('admin.jobs', ['state' => 'queued', 'jobs' => [], 'next' => null, 'adminCounts' => null, 'isAdmin' => true, 'errors' => new ViewErrorBag])->render();
        $this->assertStringContainsString('<p class="empty-box">no queued jobs.</p>', $queued);
        $this->assertStringNotContainsString('/retry', $queued);
    }

    private function ensureJobRoutes(): void
    {
        if (Route::has('admin.jobs')) {
            return;
        }
        Route::get('/admin/jobs', static fn (): string => '')->name('admin.jobs');
        Route::get('/admin/jobs/status/{state}', static fn (): string => '')->name('admin.jobs.status');
        Route::get('/admin/jobs/status/{state}/after/{cursor}', static fn (): string => '')->name('admin.jobs.after');
        Route::post('/admin/jobs/{id}/retry', static fn (): string => '')->name('admin.jobs.retry');
        Route::getRoutes()->refreshNameLookups();
    }

    /**
     * @param  array<string, mixed>  $paste
     * @param  array<string, mixed>|null  $preview
     */
    private function fakeDetail(array $paste, ?array $preview = ['mode' => 'plain', 'lines' => [], 'truncated' => false]): void
    {
        Http::fake([
            self::CORE.'/mod/pastes/'.self::ID => Http::response(['paste' => $paste, 'preview' => $preview, 'reports' => [self::reportJson()], 'flags' => [self::flagJson()]]),
            self::CORE.'/pastes/'.self::ID.'/comments?*' => Http::response(['items' => [self::commentJson()], 'next' => null]),
        ]);
    }

    private function page(string $path): string
    {
        return (string) $this->get($path)->assertOk()->getContent();
    }

    private function form(string $html, string $action): string
    {
        $found = preg_match('#<form method="post" action="http://127\.0\.0\.1'.preg_quote($action, '#').'"[^>]*>(.*?)</form>#s', $html, $match);
        $this->assertSame(1, $found, 'no form posting to '.$action);

        return $match[1];
    }

    private function firstControl(string $form): string
    {
        $found = preg_match('#<(button|input(?! type="hidden")|select)\b[^>]*>(?:</button>)?#', $form, $match);
        $this->assertSame(1, $found);

        return $match[0];
    }

    private function assertCellsAreLabelled(string $html, int $columns): void
    {
        $found = preg_match('#<table class="[^"]*\bstack\b[^"]*">(.*?)</table>#s', $html, $table);
        $this->assertSame(1, $found);
        $this->assertSame($columns, mb_substr_count($table[1], '<th scope="col"'));
        preg_match_all('#<tr\b([^>]*)>(.*?)</tr>#s', mb_substr($table[1], (int) mb_strpos($table[1], '</thead>')), $rows, PREG_SET_ORDER);
        $this->assertNotEmpty($rows);
        foreach ($rows as [, $attributes, $row]) {
            preg_match_all('#<td\b([^>]*)>#', $row, $cells);
            $span = 0;
            foreach ($cells[1] as $cell) {
                $span += preg_match('#colspan="(\d+)"#', $cell, $colspan) === 1 ? (int) $colspan[1] : 1;
                if (! str_contains($cell, 'aria-hidden="true"')) {
                    $this->assertStringContainsString('data-label="', $cell, 'every cell carries its column name');
                }
            }
            $this->assertSame($columns, $span, 'every row spans every column');
            if (! str_contains($attributes, 'sub')) {
                $this->assertSame($columns, count($cells[1]));
            }
        }
    }

    private function assertNoQueryStrings(string $html): void
    {
        preg_match_all('#(?:href|action|formaction)="([^"]*)"#', $html, $links);
        foreach ($links[1] as $link) {
            if (str_starts_with($link, 'http://127.0.0.1/build/')) {
                continue;
            }
            $this->assertStringNotContainsString('?', $link);
        }
    }
}

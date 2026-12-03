<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\AuditRecord;
use App\Auth\TwoFactorState;
use App\Core\Admin\Data\Flag;
use App\Core\Data\PasteMeta;
use Illuminate\Support\MessageBag;
use Illuminate\Support\ViewErrorBag;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\TestCase;

final class PartialsTest extends TestCase
{
    protected function setUp(): void
    {
        parent::setUp();
        $this->app->setLocale('en');
    }

    public function test_bars_scale_each_row_to_the_largest_value_of_the_group(): void
    {
        $html = $this->render('admin.partials.bars', ['caption' => 'group', 'width' => 10, 'rows' => [
            ['label' => 'big', 'value' => 48213],
            ['label' => 'half', 'value' => 24107],
            ['label' => 'tiny', 'value' => 1],
            ['label' => 'zero', 'value' => 0],
        ]]);
        $this->assertSame([['##########', ''], ['#####', '.....'], ['#', '.........'], ['', '..........']], $this->bars($html));
        $this->assertStringContainsString('<data value="48213">48,213</data>', $html);
        $this->assertStringContainsString('<data value="0">0</data>', $html);
        $this->assertStringContainsString('<td class="bar" aria-hidden="true">', $html);
    }

    public function test_bar_width_is_clamped_and_defaults_to_24_columns(): void
    {
        $rows = [['label' => 'only', 'value' => 3]];
        $this->assertSame([[str_repeat('#', 64), '']], $this->bars($this->render('admin.partials.bars', ['caption' => 'c', 'rows' => $rows, 'width' => 1000])));
        $this->assertSame([[str_repeat('#', 8), '']], $this->bars($this->render('admin.partials.bars', ['caption' => 'c', 'rows' => $rows, 'width' => 2])));
        $this->assertSame([[str_repeat('#', 24), '']], $this->bars($this->render('admin.partials.bars', ['caption' => 'c', 'rows' => $rows, 'width' => '40'])));
        $this->assertSame([[str_repeat('#', 24), '']], $this->bars($this->render('admin.partials.bars', ['caption' => 'c', 'rows' => $rows])));
    }

    public function test_bars_handle_empty_groups_missing_and_negative_values(): void
    {
        $html = $this->render('admin.partials.bars', ['caption' => 'c', 'width' => 8, 'rows' => [
            ['label' => 'missing', 'value' => null],
            ['label' => 'text', 'value' => '12'],
            ['label' => 'negative', 'value' => -5],
            ['label' => 'none', 'value' => 0],
        ]]);
        $this->assertSame(array_fill(0, 4, ['', '........']), $this->bars($html));
        $this->assertSame(2, mb_substr_count($html, '>n/a<'));
        $this->assertStringContainsString('<data value="-5">-5</data>', $html);
        $this->assertSame([], $this->bars($this->render('admin.partials.bars', ['caption' => 'c', 'rows' => []])));
    }

    public function test_bar_rows_escape_labels_and_links_and_mark_alerts_only_when_non_zero(): void
    {
        $html = $this->render('admin.partials.bars', ['caption' => 'c', 'width' => 8, 'rows' => [
            ['label' => '<b>open</b>', 'value' => 3, 'href' => '/admin/reports"><script>', 'alert' => true],
            ['label' => 'quiet', 'value' => 0, 'alert' => true],
            ['label' => 'truthy', 'value' => 3, 'alert' => 1],
        ]]);
        $this->assertStringContainsString('&lt;b&gt;open&lt;/b&gt;', $html);
        $this->assertStringContainsString('href="/admin/reports&quot;&gt;&lt;script&gt;"', $html);
        $this->assertStringNotContainsString('<script>', $html);
        $this->assertSame(1, mb_substr_count($html, 'class="hot"'));
    }

    public function test_bar_numbers_use_the_locale_digits_and_keep_the_raw_value(): void
    {
        $this->app->setLocale('fa');
        $html = $this->render('admin.partials.bars', ['caption' => 'c', 'rows' => [['label' => 'x', 'value' => 1234]]]);
        $this->assertStringContainsString('<data value="1234">۱٬۲۳۴</data>', $html);
    }

    /** @return iterable<string, array{string, string, bool}> */
    public static function severities(): iterable
    {
        yield 'low' => ['low', '[#...]', false];
        yield 'medium' => ['medium', '[##..]', false];
        yield 'high' => ['high', '[###.]', true];
        yield 'critical' => ['critical', '[####]', true];
    }

    #[DataProvider('severities')]
    public function test_severity_gauges_fill_one_step_per_level(string $severity, string $gauge, bool $danger): void
    {
        $html = $this->render('admin.partials.severity', ['severity' => $severity]);
        $this->assertStringContainsString('<span class="gauge" aria-hidden="true">'.$gauge.'</span> '.$severity, $html);
        $this->assertStringContainsString('<span class="sr-only">'.$severity.'</span>', $this->render('admin.partials.severity', ['severity' => $severity, 'bare' => true]));
        $this->assertStringContainsString('sev-'.$severity, $html);
        $this->assertSame($danger, str_contains($html, 'tag-danger'));
    }

    public function test_severity_gauge_covers_every_level_core_knows(): void
    {
        $this->assertSame(['low', 'medium', 'high', 'critical'], Flag::SEVERITIES);
    }

    public function test_an_unknown_severity_shows_an_empty_escaped_gauge(): void
    {
        $html = $this->render('admin.partials.severity', ['severity' => '<x>']);
        $this->assertStringContainsString('[....]</span> &lt;x&gt;', $html);
        $this->assertStringNotContainsString('sev-&lt;x&gt;', $html);
        $this->assertStringNotContainsString('tag-danger', $html);
    }

    /** @return iterable<string, array{string, string, string}> */
    public static function priorities(): iterable
    {
        yield 'personal data first' => ['personal_data', '[!!!]', 'high priority'];
        yield 'illegal content' => ['illegal', '[!!!]', 'high priority'];
        yield 'malware' => ['malware', '[!!!]', 'high priority'];
        yield 'phishing' => ['phishing', '[!!!]', 'high priority'];
        yield 'harassment' => ['harassment', '[!!.]', 'medium priority'];
        yield 'copyright' => ['copyright', '[!!.]', 'medium priority'];
        yield 'spam' => ['spam', '[!..]', 'low priority'];
        yield 'other' => ['other', '[!..]', 'low priority'];
    }

    #[DataProvider('priorities')]
    public function test_report_reasons_map_to_a_triage_priority(string $reason, string $gauge, string $label): void
    {
        $html = $this->render('admin.partials.priority', ['reason' => $reason]);
        $this->assertStringContainsString('aria-hidden="true">'.$gauge.'</span><span class="sr-only">'.$label.':</span> '.__('admin.reports.reasons.'.$reason), $html);
        $this->assertSame($label === 'high priority', str_contains($html, 'tag-danger'));
    }

    public function test_an_unknown_report_reason_is_low_priority_and_escaped(): void
    {
        $html = $this->render('admin.partials.priority', ['reason' => '"><i>']);
        $this->assertStringContainsString('[!..]', $html);
        $this->assertStringContainsString('&quot;&gt;&lt;i&gt;', $html);
        $this->assertStringNotContainsString('<i>', $html);
    }

    public function test_the_chain_status_confirms_every_link_on_a_consistent_page(): void
    {
        $html = $this->render('admin.partials.chain', ['entries' => $this->chain(3), 'oldest' => true, 'result' => null]);
        $this->assertStringContainsString('[&nbsp;ok&nbsp;]</span> all 3 links to the previous entries match.', $html);
        $this->assertStringContainsString('not run in this session', $html);
        $this->assertStringNotContainsString('[&nbsp;broken&nbsp;]', $html);
    }

    public function test_the_chain_status_counts_only_links_it_can_see(): void
    {
        $html = $this->render('admin.partials.chain', ['entries' => $this->chain(3), 'oldest' => false, 'result' => null]);
        $this->assertStringContainsString('all 2 links', $html);
        $single = $this->render('admin.partials.chain', ['entries' => [$this->chain(2)[0]], 'oldest' => false, 'result' => null]);
        $this->assertStringContainsString('no links to check on this page.', $single);
        $empty = $this->render('admin.partials.chain', ['entries' => [], 'oldest' => true, 'result' => null]);
        $this->assertStringContainsString('no links to check on this page.', $empty);
    }

    public function test_the_chain_status_reports_a_broken_link_and_a_forged_genesis(): void
    {
        $entries = $this->chain(4);
        $entries[1] = $this->entry(3, str_repeat('ee', 32), $entries[1]->hash);
        $html = $this->render('admin.partials.chain', ['entries' => $entries, 'oldest' => false, 'result' => null]);
        $this->assertStringContainsString('[&nbsp;broken&nbsp;]</span> the link to the previous entry does not match at seq 3.', $html);

        $forged = $this->chain(2);
        $forged[1] = $this->entry(1, str_repeat('ab', 32), $forged[1]->hash);
        $html = $this->render('admin.partials.chain', ['entries' => $forged, 'oldest' => true, 'result' => null]);
        $this->assertStringContainsString('does not match at seq 1.', $html);
    }

    public function test_the_chain_status_lists_at_most_five_breaks(): void
    {
        $entries = [];
        for ($seq = 9; $seq >= 1; $seq--) {
            $entries[] = $this->entry($seq, str_repeat(sprintf('%02x', $seq), 32), str_repeat(sprintf('%02x', $seq + 100), 32));
        }
        $html = $this->render('admin.partials.chain', ['entries' => $entries, 'oldest' => false, 'result' => null]);
        $this->assertStringContainsString('at seq 9, 8, 7, 6, 5.', $html);
    }

    public function test_the_chain_status_shows_a_full_verification_result(): void
    {
        $html = $this->render('admin.partials.chain', ['entries' => $this->chain(2), 'oldest' => true, 'result' => [
            'web_ok' => true, 'web_checked' => 1, 'web_bad' => null,
            'core_ok' => false, 'core_checked' => 30, 'core_bad' => 12,
        ]]);
        $this->assertStringContainsString('admin panel chain</th>', $html);
        $this->assertStringContainsString('[&nbsp;ok&nbsp;]</span> intact <span class="meta nowrap">· 1 entry checked</span>', $html);
        $this->assertStringContainsString('[&nbsp;broken&nbsp;]</span> first bad entry at seq 12 <span class="meta nowrap">· 30 entries checked</span>', $html);
        $this->assertStringNotContainsString('not run in this session', $html);
    }

    public function test_a_malformed_verification_result_never_reads_as_intact(): void
    {
        $html = $this->render('admin.partials.chain', ['entries' => [], 'oldest' => true, 'result' => [
            'web_ok' => 'true', 'web_checked' => '7', 'web_bad' => '3',
            'core_ok' => 1, 'core_checked' => -4,
        ]]);
        $this->assertSame(0, mb_substr_count($html, 'intact'));
        $this->assertSame(4, mb_substr_count($html, 'an entry could not be read'));
        $this->assertSame(4, mb_substr_count($html, '0 entries checked'));
        foreach (['payments chain', 'telegram chain'] as $missing) {
            $this->assertMatchesRegularExpression('#<th scope="row">'.$missing.'</th>\s*<td><span class="tag-danger">\[&nbsp;broken&nbsp;\]</span> an entry could not be read#', $html);
        }
    }

    public function test_status_filters_mark_the_current_one_and_fall_back_to_raw_values(): void
    {
        $html = $this->render('admin.partials.status-filter', [
            'current' => 'b',
            'statuses' => ['a' => '/x/a', 'b' => '/x/b', 'c' => '/x/c'],
            'labels' => ['a' => 'first <i>', 'b' => 'second'],
        ]);
        $this->assertStringContainsString('<a href="/x/b"  aria-current="page" >[&nbsp;second&nbsp;]</a>', $html);
        $this->assertSame(1, mb_substr_count($html, 'aria-current'));
        $this->assertStringContainsString('[&nbsp;first &lt;i&gt;&nbsp;]', $html);
        $this->assertStringContainsString('[&nbsp;c&nbsp;]', $html);
        $odd = $this->render('admin.partials.status-filter', ['current' => null, 'statuses' => ['a' => '/a'], 'labels' => 'oops']);
        $this->assertStringContainsString('[&nbsp;a&nbsp;]', $odd);
        $this->assertStringNotContainsString('aria-current', $odd);
    }

    public function test_the_reason_field_is_required_bounded_and_needs_the_confirmation(): void
    {
        $html = $this->render('admin.partials.reason', ['prefix' => 'moderate']);
        $this->assertStringContainsString('<label for="moderate-reason">reason</label>', $html);
        $this->assertStringContainsString('id="moderate-reason" name="reason" required maxlength="500"', $html);
        $this->assertStringContainsString('aria-describedby="moderate-reason-hint"', $html);
        $this->assertStringContainsString('<input type="checkbox" name="confirm" value="1" required>i confirm this action', $html);
    }

    public function test_the_reason_field_never_builds_an_id_from_an_unsafe_prefix(): void
    {
        foreach (['x" onfocus="alert(1)', 'Upper', '1digit', str_repeat('a', 40), ''] as $prefix) {
            $html = $this->render('admin.partials.reason', ['prefix' => $prefix]);
            $this->assertStringContainsString('id="reason" name="reason"', $html);
            $this->assertStringNotContainsString('onfocus', $html);
        }
        $this->assertStringContainsString('id="reason"', $this->render('admin.partials.reason'));
    }

    public function test_paste_status_marks_everything_but_active_as_a_danger(): void
    {
        foreach (PasteMeta::STATUSES as $status) {
            $html = $this->render('admin.partials.paste-status', ['status' => $status]);
            $this->assertStringContainsString('state-'.$status, $html);
            $this->assertSame($status !== 'active', str_contains($html, 'tag-danger'));
        }
        $this->assertStringContainsString('&lt;b&gt;', $this->render('admin.partials.paste-status', ['status' => '<b>']));
    }

    public function test_paste_properties_list_only_what_is_set(): void
    {
        $plain = $this->paste([]);
        $this->assertStringContainsString('<span class="meta">none</span>', $this->render('admin.partials.paste-props', ['paste' => $plain]));
        $this->assertSame('', trim($this->render('admin.partials.paste-props', ['paste' => $plain, 'short' => true])));
        $marked = $this->paste(['pinned' => true, 'encrypted' => true, 'has_password' => true, 'burn_after_read' => true, 'comments_enabled' => false]);
        $short = $this->render('admin.partials.paste-props', ['paste' => $marked, 'short' => true]);
        foreach (['[pin]', '[encrypted]', '[pw]', '[burn]', '[no comments]'] as $mark) {
            $this->assertStringContainsString($mark, $short);
        }
        $long = $this->render('admin.partials.paste-props', ['paste' => $marked]);
        $this->assertStringContainsString('[encrypted]', $long);
        $this->assertStringContainsString('[delete after the first view]', $long);
        $this->assertStringContainsString('[comments off]', $long);
    }

    public function test_the_admin_navigation_counts_the_queue_and_hides_admin_sections_from_moderators(): void
    {
        $html = $this->render('admin.partials.head', ['section' => 'flags', 'adminCounts' => ['reports' => 1234, 'flags' => 0, 'appeals' => 2, 'held' => 1], 'isAdmin' => false]);
        $this->assertStringContainsString('[&nbsp;to review 99+&nbsp;]', $html);
        $this->assertStringContainsString('reports (all) <span class="count">(1,234)</span>', $html);
        $this->assertMatchesRegularExpression('#<summary aria-haspopup="true" class="current"><span\s*>\[&nbsp;automatic warnings \(all\)&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;\]</span></summary>#', $html);
        $this->assertSame(1, mb_substr_count($html, 'aria-current'));
        foreach (['blocklist', 'bans', 'jobs', 'audit', 'payments', 'ranks'] as $section) {
            $this->assertStringNotContainsString('/admin/'.$section.'"', $html);
        }
    }

    public function test_the_admin_navigation_shows_admin_sections_to_admins(): void
    {
        $html = $this->render('admin.partials.head', ['section' => 'audit', 'adminCounts' => null, 'isAdmin' => true]);
        foreach (['blocklist', 'bans', 'audit', 'jobs', 'payments', 'ranks'] as $section) {
            $this->assertStringContainsString('/admin/'.$section.'"', $html);
        }
        $this->assertStringContainsString('>[&nbsp;to review&nbsp;]</a>', $html);
        $this->assertStringNotContainsString('class="count"', $html);
    }

    public function test_the_admin_navigation_survives_missing_data_and_shows_action_errors(): void
    {
        $html = $this->render('admin.partials.head', ['errors' => (new ViewErrorBag)->put('default', new MessageBag(['action' => ['<b>nope</b>']]))]);
        $this->assertStringContainsString('>[&nbsp;to review&nbsp;]</a>', $html);
        $this->assertStringNotContainsString('aria-current', $html);
        $this->assertStringNotContainsString('/admin/audit"', $html);
        $this->assertStringContainsString('[!] &lt;b&gt;nope&lt;/b&gt;', $html);
        $odd = $this->render('admin.partials.head', ['adminCounts' => ['reports' => '9', 'flags' => -1], 'isAdmin' => 1]);
        $this->assertStringContainsString('>[&nbsp;to review&nbsp;]</a>', $odd);
        $this->assertStringNotContainsString('/admin/audit"', $odd);
        $this->assertMatchesRegularExpression('#class="current"><span\s*>\[&nbsp;numbers&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;\]#', $this->render('admin.partials.head', ['section' => 'dashboard']));
    }

    public function test_the_two_factor_state_is_a_text_checkbox(): void
    {
        $this->assertStringContainsString('notice-ok">[x] on', $this->render('account.partials.two-factor-state', ['state' => TwoFactorState::On]));
        $this->assertStringContainsString('">[ ] off', $this->render('account.partials.two-factor-state', ['state' => TwoFactorState::Off]));
        $this->assertStringContainsString('meta">[ ] started, not finished', $this->render('account.partials.two-factor-state', ['state' => TwoFactorState::Pending]));
    }

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     */
    private function render(string $view, array $data = []): string
    {
        return view($view, $data + ['errors' => new ViewErrorBag])->render();
    }

    /** @return list<array{string, string}> */
    private function bars(string $html): array
    {
        preg_match_all('#<span class="bar-fill">(\#*)</span><span class="bar-track">(\.*)</span>#', $html, $matches, PREG_SET_ORDER);

        return array_map(static fn (array $match): array => [$match[1], $match[2]], $matches);
    }

    /** @return list<AuditRecord> */
    private function chain(int $length): array
    {
        $entries = [];
        $previous = str_repeat('0', 64);
        for ($seq = 1; $seq <= $length; $seq++) {
            $hash = hash('sha256', 'entry-'.$seq);
            $entries[] = $this->entry($seq, $previous, $hash);
            $previous = $hash;
        }

        return array_reverse($entries);
    }

    private function entry(int $seq, string $prevHash, string $hash): AuditRecord
    {
        return new AuditRecord($seq, '2026-10-31T09:00:00.000000Z', '0199a2d0-0000-7e5f-8a9b-0c1d2e3f4a5b', 'root_admin', 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', [], str_repeat('0', 32), $prevHash, $hash);
    }

    /** @param array<string, mixed> $overrides */
    private function paste(array $overrides): PasteMeta
    {
        return PasteMeta::fromArray($overrides + [
            'id' => 'Ab3dE5gH9jK1',
            'title' => 'hello',
            'owner_id' => null,
            'owner_name' => null,
            'syntax' => 'text',
            'visibility' => 'public',
            'status' => 'active',
            'tombstone_reason' => null,
            'encrypted' => false,
            'burn_after_read' => false,
            'has_password' => false,
            'comments_enabled' => true,
            'size_bytes' => 9,
            'line_count' => 1,
            'views' => 3,
            'comment_count' => 0,
            'pinned' => false,
            'created_at' => '2026-10-31T09:00:00Z',
            'expires_at' => null,
            'status_changed_at' => null,
            'blob_hash' => str_repeat('ab', 32),
            'has_creator_ip' => true,
        ]);
    }
}

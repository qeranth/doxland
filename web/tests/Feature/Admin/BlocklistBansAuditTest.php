<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Auth\AdminAudit;
use App\Auth\ClientIp;
use App\Http\Controllers\Admin\AuditController;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class BlocklistBansAuditTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const ENTRY = '0199a2f5-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const BAN = '0199a2f6-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
        ]);
    }

    public function test_blocklist_lists_adds_and_removes(): void
    {
        $hash = str_repeat('cd', 32);
        $entry = ['id' => self::ENTRY, 'kind' => 'exact', 'hash' => $hash, 'reason' => 'known dox', 'source_paste' => 'Ab3dE5gH9jK1', 'created_by' => '0199a2f5-0000-7e5f-8a9b-0c1d2e3f4a5b', 'created_at' => '2026-10-31T09:00:00Z'];
        Http::fake([
            self::CORE.'/mod/blocklist?*' => Http::response(['items' => [$entry], 'next' => null]),
            self::CORE.'/mod/blocklist' => Http::response(['entry' => $entry], 201),
            self::CORE.'/mod/blocklist/'.self::ENTRY.'/delete' => Http::response(null, 204),
        ]);
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->get('/admin/blocklist')->assertOk()->assertSee($hash)->assertSee('known dox');

        $this->post('/admin/blocklist', ['kind' => 'exact', 'hash' => mb_strtoupper($hash), 'reason' => 'known dox', 'confirm' => '1'])->assertRedirect('/admin/blocklist');
        Http::assertSent(fn (Request $request): bool => $request->method() === 'POST' && str_ends_with($request->url(), '/mod/blocklist') && $request['hash'] === $hash && $request['kind'] === 'exact');

        $this->post('/admin/blocklist', ['kind' => 'exact', 'hash' => 'xyz', 'reason' => 'r', 'confirm' => '1'])->assertRedirect('/admin/blocklist');
        $this->post('/admin/blocklist', ['kind' => 'fuzzy', 'hash' => $hash, 'reason' => 'r', 'confirm' => '1'])->assertRedirect('/admin/blocklist');

        $this->post('/admin/blocklist/'.self::ENTRY.'/delete', ['reason' => 'false positive', 'confirm' => '1'])->assertRedirect('/admin/blocklist');
        $this->assertSame(['admin.blocklist.add', 'admin.blocklist.remove'], $this->auditActions());
    }

    public function test_bans_list_names_users_and_lifting_clears_the_web_ban(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        $user = $this->makeUser();
        User::query()->whereKey($user->id)->update(['banned_at' => CarbonImmutable::now(), 'banned_by' => $admin->id, 'ban_reason' => 'spam']);
        $ban = ['id' => self::BAN, 'kind' => 'user', 'subject' => $user->id, 'reason' => 'spam', 'created_by' => $admin->id, 'created_at' => '2026-10-31T09:00:00Z', 'expires_at' => null, 'lifted_at' => null, 'lifted_by' => null];
        Http::fake([
            self::CORE.'/mod/bans?*' => Http::response(['items' => [$ban, ['kind' => 'ip', 'subject' => str_repeat('ef', 16), 'id' => '0199a2f7-1c3d-7e5f-8a9b-0c1d2e3f4a5b'] + $ban], 'next' => null]),
            self::CORE.'/mod/bans/'.self::BAN.'/lift' => Http::response(['ban' => ['lifted_at' => '2026-10-31T10:00:00Z', 'lifted_by' => $admin->id] + $ban]),
        ]);
        $this->signIn($admin);
        $this->get('/admin/bans')->assertOk()->assertSee('alice_01')->assertSee('efefefefefef');
        $this->post('/admin/bans/'.self::BAN.'/lift', ['reason' => 'appeal', 'confirm' => '1'])->assertRedirect('/admin/bans');
        $this->assertFalse($user->refresh()->isBanned());
        $this->assertSame(['admin.ban.lift'], $this->auditActions());
    }

    public function test_audit_pages_and_verification(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        app(AdminAudit::class)->append($admin, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', ['reason' => 'spam <b>'], ClientIp::hashOf('127.0.0.1'));
        Http::fake([
            self::CORE.'/mod/audit?*' => Http::response(['items' => [[
                'seq' => 7, 'at' => '2026-10-31T09:00:00.123456Z', 'actor_id' => $admin->id, 'actor_name' => 'root_admin', 'actor_role' => 'admin',
                'action' => 'paste.hide', 'target_type' => 'paste', 'target_id' => 'Ab3dE5gH9jK1', 'reason' => 'spam', 'details' => [],
                'prev_hash' => str_repeat('0', 64), 'hash' => str_repeat('1', 64),
            ]], 'next_before' => null]),
            self::CORE.'/mod/audit/verify' => Http::response(['ok' => true, 'checked' => 7, 'first_bad_seq' => null]),
        ]);
        $this->signIn($admin);
        $this->get('/admin/audit')->assertOk()->assertSee('admin.paste.hide')->assertSee('spam &lt;b&gt;', false);
        $this->get('/admin/audit/core')->assertOk()->assertSee('paste.hide')->assertSee('111111111111');
        $this->post('/admin/audit/verify')->assertStatus(303)->assertRedirect('/admin/audit');
        $result = session(AuditController::RESULT_FLASH);
        $this->assertIsArray($result);
        $this->assertTrue($result['web_ok']);
        $this->assertSame(1, $result['web_checked']);
        $this->assertTrue($result['core_ok']);
        $this->assertSame(['admin.paste.hide', 'admin.audit.verify'], $this->auditActions());
        $this->get('/admin/audit')->assertOk()->assertSee('7 entries checked');
    }

    public function test_core_audit_accepts_every_target_type_core_writes(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        $entry = static fn (int $seq, string $action, string $type): array => [
            'seq' => $seq, 'at' => '2026-10-31T09:00:00.123456Z', 'actor_id' => $admin->id, 'actor_name' => 'root_admin', 'actor_role' => 'admin',
            'action' => $action, 'target_type' => $type, 'target_id' => '01a197c3-195b-7072-9d14-613c9f578317', 'reason' => '', 'details' => ['bulk_id' => null],
            'prev_hash' => str_repeat('0', 64), 'hash' => str_repeat('2', 64),
        ];
        $items = [
            $entry(13, 'appeal.grant', 'appeal'),
            $entry(12, 'note.add', 'note'),
            $entry(11, 'collection.hide', 'collection'),
            $entry(10, 'job.retry', 'job'),
        ];
        Http::fake([self::CORE.'/mod/audit?*' => Http::sequence()
            ->push(['items' => $items, 'next_before' => null])
            ->push(['items' => [$entry(14, 'paste.hide', 'revision')], 'next_before' => null])]);
        $this->signIn($admin);
        $page = $this->get('/admin/audit/core')->assertOk();
        foreach (['appeal.grant', 'note.add', 'collection.hide', 'job.retry'] as $action) {
            $page->assertSee($action);
        }
        $this->get('/admin/audit/core')->assertStatus(503);
    }

    public function test_audit_paging_uses_seq(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        $audit = app(AdminAudit::class);
        for ($i = 0; $i < 55; $i++) {
            $audit->append($admin, 'admin.paste.pin', 'paste', sprintf('P4steNumb%03d', $i), [], ClientIp::hashOf('127.0.0.1'));
        }
        $this->signIn($admin);
        $last = (int) $this->dbValue('SELECT max(seq) FROM admin_audit');
        $page = $this->get('/admin/audit')->assertOk()->assertSee('P4steNumb054')->assertDontSee('P4steNumb004');
        $page->assertSee('/admin/audit/before/'.($last - 49), false);
        $this->get('/admin/audit/before/'.($last - 49))->assertOk()->assertSee('P4steNumb004')->assertDontSee('P4steNumb005');
        $this->get('/admin/audit/before/0')->assertNotFound();
    }
}

<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Auth\AdminAudit;
use App\Auth\AuditRecord;
use App\Auth\ClientIp;
use Carbon\CarbonImmutable;
use Illuminate\Database\QueryException;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class AuditChainTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    public function test_appends_form_a_verifiable_chain(): void
    {
        $audit = app(AdminAudit::class);
        $admin = $this->makeUser('root_admin', 'admin');
        $ip = ClientIp::hashOf('203.0.113.7');
        $first = $audit->append($admin, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', ['reason' => 'spam / ünïcode "quoted"'], $ip);
        $second = $audit->append($admin, 'admin.user.role', 'user', $admin->id, ['to' => 'moderator', 'from' => 'user', 'n' => 3, 'flag' => true, 'none' => null], $ip);
        $third = $audit->append($admin, 'admin.audit.verify', 'audit', 'chains', [], $ip);

        $this->assertSame(str_repeat('0', 64), $first->prevHash);
        $this->assertSame($first->hash, $second->prevHash);
        $this->assertSame($second->hash, $third->prevHash);
        $this->assertMatchesRegularExpression('/\A\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{6}Z\z/', $first->at);

        $result = $audit->verify();
        $this->assertTrue($result->ok);
        $this->assertSame(3, $result->checked);
        $this->assertNull($result->firstBadSeq);
    }

    public function test_canonical_form_sorts_keys_and_keeps_unicode_and_slashes(): void
    {
        $record = new AuditRecord(1, '2026-10-31T09:00:00.123456Z', '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'root_admin', 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', ['z' => 1, 'a' => 'x/ü'], str_repeat('a', 32), str_repeat('0', 64), '');
        $this->assertSame(
            '{"action":"admin.paste.hide","actor_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b","actor_username":"root_admin","at":"2026-10-31T09:00:00.123456Z","details":{"a":"x/ü","z":1},"ip_hash":"'.str_repeat('a', 32).'","target_id":"Ab3dE5gH9jK1","target_type":"paste"}',
            AdminAudit::canonical($record),
        );
        $this->assertSame(hash('sha256', str_repeat("\0", 32).AdminAudit::canonical($record)), AdminAudit::hashOf($record));
        $empty = new AuditRecord(1, '2026-10-31T09:00:00.000000Z', 'x', 'y', 'admin.a.b', 't', 'i', [], str_repeat('a', 32), str_repeat('0', 64), '');
        $this->assertStringContainsString('"details":{}', AdminAudit::canonical($empty));
    }

    public function test_the_table_rejects_update_delete_and_truncate(): void
    {
        $admin = $this->makeUser('root_admin', 'admin');
        app(AdminAudit::class)->append($admin, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', [], ClientIp::hashOf('127.0.0.1'));
        foreach ([
            "UPDATE admin_audit SET action = 'admin.paste.restore'",
            'DELETE FROM admin_audit',
            'TRUNCATE admin_audit',
        ] as $statement) {
            try {
                DB::transaction(static fn () => DB::statement($statement));
                $this->fail('statement succeeded: '.$statement);
            } catch (QueryException $exception) {
                $this->assertStringContainsString('append-only', $exception->getMessage());
            }
        }
        $this->assertSame(1, DB::table('admin_audit')->count());
    }

    public function test_tampering_with_a_row_is_detected_at_that_row(): void
    {
        $audit = app(AdminAudit::class);
        $admin = $this->makeUser('root_admin', 'admin');
        $ip = ClientIp::hashOf('127.0.0.1');
        $audit->append($admin, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', ['reason' => 'one'], $ip);
        $second = $audit->append($admin, 'admin.paste.remove', 'paste', 'Ab3dE5gH9jK1', ['reason' => 'two'], $ip);
        $audit->append($admin, 'admin.paste.restore', 'paste', 'Ab3dE5gH9jK1', ['reason' => 'three'], $ip);

        DB::statement('ALTER TABLE admin_audit DISABLE TRIGGER admin_audit_no_update');
        DB::update('UPDATE admin_audit SET details = ? WHERE seq = ?', ['{"reason":"edited"}', $second->seq]);
        DB::statement('ALTER TABLE admin_audit ENABLE TRIGGER admin_audit_no_update');

        $result = $audit->verify();
        $this->assertFalse($result->ok);
        $this->assertSame($second->seq, $result->firstBadSeq);
    }

    public function test_details_are_sealed_under_the_month_key_and_the_chain_covers_the_sealed_bytes(): void
    {
        $audit = app(AdminAudit::class);
        $admin = $this->makeUser('root_admin', 'admin');
        $entry = $audit->append($admin, 'admin.user.ban', 'user', $admin->id, ['reason' => 'canary-reason-5Z'], ClientIp::hashOf('127.0.0.1'));
        $row = DB::selectOne("SELECT details::text AS details, encode(details_sealed, 'hex') AS sealed FROM admin_audit WHERE seq = ?", [$entry->seq]);
        $this->assertIsObject($row);
        $columns = get_object_vars($row);
        $this->assertSame('{}', $columns['details'] ?? null);
        $sealed = $columns['sealed'] ?? null;
        $this->assertIsString($sealed);
        $this->assertStringNotContainsString(bin2hex('canary'), $sealed);
        $this->assertStringStartsWith(bin2hex("DXS1\x01\x21\x01"), $sealed);
        $this->assertSame(['reason' => 'canary-reason-5Z'], $audit->page(null)['items'][0]->details);
        $this->assertNotNull($this->dbValue('SELECT 1 FROM object_keys WHERE domain = 33 AND ref = ?', [CarbonImmutable::now('UTC')->format('Y-m')]));
        $this->assertTrue($audit->verify()->ok);
    }

    public function test_deleting_a_row_breaks_the_link_of_the_next_row(): void
    {
        $audit = app(AdminAudit::class);
        $admin = $this->makeUser('root_admin', 'admin');
        $ip = ClientIp::hashOf('127.0.0.1');
        $audit->append($admin, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', [], $ip);
        $second = $audit->append($admin, 'admin.paste.remove', 'paste', 'Ab3dE5gH9jK1', [], $ip);
        $third = $audit->append($admin, 'admin.paste.restore', 'paste', 'Ab3dE5gH9jK1', [], $ip);

        DB::statement('ALTER TABLE admin_audit DISABLE TRIGGER admin_audit_no_update');
        DB::delete('DELETE FROM admin_audit WHERE seq = ?', [$second->seq]);
        DB::statement('ALTER TABLE admin_audit ENABLE TRIGGER admin_audit_no_update');

        $result = $audit->verify();
        $this->assertFalse($result->ok);
        $this->assertSame($third->seq, $result->firstBadSeq);
    }

    public function test_recomputed_hash_with_forged_prev_hash_is_still_detected(): void
    {
        $audit = app(AdminAudit::class);
        $admin = $this->makeUser('root_admin', 'admin');
        $ip = ClientIp::hashOf('127.0.0.1');
        $first = $audit->append($admin, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', ['reason' => 'one'], $ip);
        $second = $audit->append($admin, 'admin.paste.remove', 'paste', 'Ab3dE5gH9jK1', ['reason' => 'two'], $ip);

        $this->assertNotNull($second->sealed);
        $forged = $first->withSealed($second->sealed);
        DB::statement('ALTER TABLE admin_audit DISABLE TRIGGER admin_audit_no_update');
        DB::update(
            "UPDATE admin_audit SET details_sealed = (SELECT details_sealed FROM admin_audit WHERE seq = ?), hash = decode(?, 'hex') WHERE seq = ?",
            [$second->seq, AdminAudit::hashOf($forged), $first->seq],
        );
        DB::statement('ALTER TABLE admin_audit ENABLE TRIGGER admin_audit_no_update');
        $this->assertSame([], app(AdminAudit::class)->page(null)['items'][1]->details);

        $result = $audit->verify();
        $this->assertFalse($result->ok);
        $this->assertSame($second->seq, $result->firstBadSeq);
    }

    public function test_verify_command_reports_the_result(): void
    {
        $audit = app(AdminAudit::class);
        $admin = $this->makeUser('root_admin', 'admin');
        $entry = $audit->append($admin, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', [], ClientIp::hashOf('127.0.0.1'));
        $this->command('doxland:audit-verify')->expectsOutputToContain('1 entries checked')->assertSuccessful();

        DB::statement('ALTER TABLE admin_audit DISABLE TRIGGER admin_audit_no_update');
        DB::update("UPDATE admin_audit SET target_id = 'Zz3dE5gH9jK1' WHERE seq = ?", [$entry->seq]);
        DB::statement('ALTER TABLE admin_audit ENABLE TRIGGER admin_audit_no_update');
        $this->command('doxland:audit-verify')->expectsOutputToContain('broken at seq '.$entry->seq)->assertFailed();
    }

    public function test_invalid_entries_are_refused(): void
    {
        $this->expectException(\InvalidArgumentException::class);
        app(AdminAudit::class)->append($this->makeUser('root_admin', 'admin'), 'Admin.Bad', 'paste', 'x', [], ClientIp::hashOf('127.0.0.1'));
    }
}

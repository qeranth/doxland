<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class DirectoryTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    public function test_changed_accounts_are_pushed_once_as_the_directory_service(): void
    {
        $this->makeUser();
        $bob = $this->makeUser('bob_02');
        $staff = $this->staff('admin', 'root_admin');
        DB::update("UPDATE users SET banned_at = now(), banned_by = ?, ban_reason = 'spam', directory_version = directory_version + 1 WHERE id = ?", [$staff->id, $bob->id]);

        $this->command('doxland:directory-sync')->assertSuccessful();
        $requests = $this->serviceRequests('core', 'POST /users/directory');
        $this->assertCount(3, $requests);
        $bodies = [];
        foreach ($requests as $request) {
            $this->assertSame('service:directory', $this->actorHeader($request));
            $data = $request->data();
            $username = $data['username'] ?? null;
            $this->assertIsString($username);
            $bodies[$username] = $data;
        }
        ksort($bodies);
        $this->assertSame(['user_id', 'username', 'role', 'state', 'joined_at', 'version'], array_keys($bodies['alice_01']));
        $this->assertSame('active', $bodies['alice_01']['state']);
        $this->assertSame('user', $bodies['alice_01']['role']);
        $this->assertSame('admin', $bodies['root_admin']['role']);
        $this->assertSame('banned', $bodies['bob_02']['state']);
        $joined = $bodies['alice_01']['joined_at'] ?? null;
        $this->assertIsString($joined);
        $this->assertMatchesRegularExpression('/\A\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z\z/', $joined);
        $this->assertSame(0, $this->dbValue('SELECT count(*) FROM users WHERE directory_synced < directory_version'));

        $this->command('doxland:directory-sync')->assertSuccessful();
        $this->assertCount(3, $this->serviceRequests('core', 'POST /users/directory'));
    }

    public function test_role_username_and_ban_changes_bump_the_directory_version_and_others_do_not(): void
    {
        $alice = $this->makeUser();
        $staff = $this->staff('admin', 'root_admin');
        $this->command('doxland:directory-sync')->assertSuccessful();
        $start = $this->directoryVersion($alice->id);

        DB::update('UPDATE users SET updated_at = now() WHERE id = ?', [$alice->id]);
        $this->assertSame($start, $this->dbValue('SELECT directory_version FROM users WHERE id = ?', [$alice->id]));
        DB::update("UPDATE users SET role = 'user' WHERE id = ?", [$alice->id]);
        $this->assertSame($start, $this->dbValue('SELECT directory_version FROM users WHERE id = ?', [$alice->id]));
        DB::update("UPDATE users SET role = 'moderator' WHERE id = ?", [$alice->id]);
        $this->assertSame($start + 1, $this->directoryVersion($alice->id));
        DB::update("UPDATE users SET username = 'alice_99' WHERE id = ?", [$alice->id]);
        $this->assertSame($start + 2, $this->directoryVersion($alice->id));
        DB::update("UPDATE users SET banned_at = now(), banned_by = ?, ban_reason = 'spam', directory_version = directory_version + 1 WHERE id = ?", [$staff->id, $alice->id]);
        $this->assertSame($start + 3, $this->dbValue('SELECT directory_version FROM users WHERE id = ?', [$alice->id]));
        DB::update('UPDATE users SET banned_at = now() WHERE id = ?', [$alice->id]);
        $this->assertSame($start + 3, $this->dbValue('SELECT directory_version FROM users WHERE id = ?', [$alice->id]));

        $this->command('doxland:directory-sync')->assertSuccessful();
        $pushes = array_values(array_filter($this->serviceRequests('core', 'POST /users/directory'), static fn (Request $request): bool => ($request->data()['user_id'] ?? null) === $alice->id));
        $this->assertNotSame([], $pushes);
        $this->assertSame(['username' => 'alice_99', 'role' => 'moderator', 'state' => 'banned', 'version' => $start + 3], array_intersect_key($pushes[count($pushes) - 1]->data(), ['username' => 1, 'role' => 1, 'state' => 1, 'version' => 1]));
    }

    private function directoryVersion(string $id): int
    {
        $version = $this->dbValue('SELECT directory_version FROM users WHERE id = ?', [$id]);
        $this->assertIsInt($version);

        return $version;
    }

    public function test_a_refused_or_stale_push_stays_pending_and_the_command_fails(): void
    {
        $alice = $this->makeUser();
        $this->coreService('POST /users/directory', Http::response(['error' => ['code' => 'unavailable', 'message' => 'x']], 503));
        $this->command('doxland:directory-sync')->assertFailed();
        $this->assertSame(0, $this->dbValue('SELECT directory_synced FROM users WHERE id = ?', [$alice->id]));

        $this->coreService('POST /users/directory', Http::response(['applied' => false, 'version' => 0]));
        $this->command('doxland:directory-sync')->assertFailed();
        $this->assertSame(0, $this->dbValue('SELECT directory_synced FROM users WHERE id = ?', [$alice->id]));
    }

    public function test_a_full_push_marks_every_account_again(): void
    {
        $this->makeUser();
        $this->makeUser('bob_02');
        $this->command('doxland:directory-sync')->assertSuccessful();
        $before = count($this->serviceRequests('core', 'POST /users/directory'));
        $this->command('doxland:directory-sync', ['--all' => true])->assertSuccessful();
        $this->assertCount($before + 2, $this->serviceRequests('core', 'POST /users/directory'));
        $this->assertSame(0, $this->dbValue('SELECT count(*) FROM users WHERE directory_synced < directory_version'));
    }
}

<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\UsernamePolicy;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Hash;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ConsoleTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    public function test_create_admin_asks_for_a_hidden_password(): void
    {
        $this->command('doxland:create-admin')
            ->expectsQuestion('Username', 'Site_Ops')
            ->expectsQuestion('Password (10 to 128 characters)', self::PASSWORD)
            ->expectsQuestion('Repeat the password', self::PASSWORD)
            ->doesntExpectOutputToContain(self::PASSWORD)
            ->assertSuccessful();
        $user = User::query()->where('username', 'site_ops')->firstOrFail();
        $this->assertSame('admin', $user->role);
        $this->assertTrue(Hash::check(self::PASSWORD, $user->password));
        $this->assertSame(['admin.console.create_admin'], $this->auditActions());
    }

    public function test_create_admin_refuses_bad_input(): void
    {
        $this->command('doxland:create-admin')
            ->expectsQuestion('Username', 'site_ops')
            ->expectsQuestion('Password (10 to 128 characters)', self::PASSWORD)
            ->expectsQuestion('Repeat the password', 'something-else-1')
            ->assertFailed();
        $this->command('doxland:create-admin')
            ->expectsQuestion('Username', 'site_ops')
            ->expectsQuestion('Password (10 to 128 characters)', 'qwertyuiop')
            ->expectsQuestion('Repeat the password', 'qwertyuiop')
            ->assertFailed();
        $this->command('doxland:create-admin')->expectsQuestion('Username', 'x')->assertFailed();
        $this->assertSame(0, User::query()->count());
    }

    public function test_create_admin_may_take_a_reserved_name_that_members_cannot_register(): void
    {
        $this->assertSame('username_reserved', UsernamePolicy::violation('admin'));
        $this->command('doxland:create-admin')
            ->expectsQuestion('Username', 'admin')
            ->expectsQuestion('Password (10 to 128 characters)', self::PASSWORD)
            ->expectsQuestion('Repeat the password', self::PASSWORD)
            ->assertSuccessful();
        $user = User::query()->where('username', 'admin')->firstOrFail();
        $this->assertSame('admin', $user->role);
        $this->assertSame(['admin.console.create_admin'], $this->auditActions());
        $this->command('doxland:create-admin')
            ->expectsQuestion('Username', 'admin')
            ->expectsOutputToContain('admin is already an admin.')
            ->assertSuccessful();
        $this->assertSame(1, User::query()->where('username', 'admin')->count());
    }

    public function test_create_admin_needs_a_terminal(): void
    {
        $this->command('doxland:create-admin', ['--no-interaction' => true])->assertFailed();
        $this->assertSame(0, User::query()->count());
    }

    public function test_create_admin_promotes_an_existing_user_and_signs_them_out(): void
    {
        $user = $this->makeUser();
        $session = $this->registerSession($user);
        $this->command('doxland:create-admin')
            ->expectsQuestion('Username', 'alice_01')
            ->expectsConfirmation('Promote the existing user alice_01 to admin?', 'yes')
            ->assertSuccessful();
        $this->assertSame('admin', $user->refresh()->role);
        $this->assertSame('revoked', $this->sessionState($session['id']));
        $this->assertSame(['admin.console.promote'], $this->auditActions());
    }

    public function test_prune_removes_old_rows_only(): void
    {
        $user = $this->makeUser();
        $old = $this->registerSession($user, CarbonImmutable::now()->subDays(31));
        $fresh = $this->registerSession($user);
        DB::insert("INSERT INTO login_attempts (username, user_id, ip_hash, outcome, created_at) VALUES ('alice_01', ?, decode(?, 'hex'), 'success', now() - interval '31 days')", [$user->id, str_repeat('ab', 16)]);
        DB::insert("INSERT INTO login_attempts (username, user_id, ip_hash, outcome) VALUES ('alice_01', ?, decode(?, 'hex'), 'success')", [$user->id, str_repeat('ab', 16)]);
        $this->command('doxland:prune-auth')->assertSuccessful();
        $this->assertSame('missing', $this->sessionState($old['id']));
        $this->assertSame('active', $this->sessionState($fresh['id']));
        $this->assertSame(1, DB::table('login_attempts')->count());
    }

    public function test_prune_works_in_bounded_batches_and_validates_its_batch_size(): void
    {
        $user = $this->makeUser();
        for ($i = 0; $i < 250; $i++) {
            DB::insert("INSERT INTO login_attempts (username, user_id, ip_hash, outcome, created_at) VALUES ('alice_01', ?, decode(?, 'hex'), 'bad_credentials', now() - interval '40 days')", [$user->id, str_repeat('cd', 16)]);
        }
        $this->command('doxland:prune-auth', ['--batch' => '100'])->expectsOutputToContain('pruned 250 login attempts')->assertSuccessful();
        $this->assertSame(0, DB::table('login_attempts')->count());
        foreach (['0', '99', '5001', 'all', '1e3'] as $bad) {
            $this->command('doxland:prune-auth', ['--batch' => $bad])->assertExitCode(2);
        }
    }
}

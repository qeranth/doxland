<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Auth\Bans;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class UsersTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
            self::CORE.'/mod/notes*' => Http::response(['items' => [], 'next' => null]),
            self::CORE.'/users/*/pastes*' => Http::response(['items' => [self::pasteJson(['visibility' => 'private', 'title' => 'private notes'])], 'next' => null]),
        ]);
    }

    public function test_list_paginates_with_signed_cursors(): void
    {
        $base = CarbonImmutable::parse('2026-10-01 00:00:00.123456');
        for ($i = 0; $i < 55; $i++) {
            $user = $this->makeUser(sprintf('user_%02d', $i));
            DB::update('UPDATE users SET created_at = ? WHERE id = ?', [$base->addSeconds($i)->format('Y-m-d H:i:s.uP'), $user->id]);
        }
        $this->signIn($this->staff());
        $first = $this->get('/admin/users')->assertOk()->assertSee('mod_one')->assertSee('user_54')->assertDontSee('user_05');
        if (preg_match('#/admin/users/after/([A-Za-z0-9_-]+)#', (string) $first->getContent(), $match) !== 1) {
            $this->fail('no next page link');
        }
        $this->get('/admin/users/after/'.$match[1])->assertOk()->assertSee('user_05')->assertSee('user_00')->assertDontSee('user_06');
        $tampered = $match[1];
        $tampered[3] = $tampered[3] === 'A' ? 'B' : 'A';
        $this->get('/admin/users/after/'.$tampered)->assertNotFound();
    }

    public function test_search_redirects_to_a_clean_path_and_escapes_like_wildcards(): void
    {
        $this->makeUser('ab_cd');
        $this->makeUser('abxcd');
        $this->signIn($this->staff());
        $this->post('/admin/users/search', ['q' => ' AB_ '])->assertStatus(303)->assertRedirect('/admin/users/search/ab_');
        $this->get('/admin/users/search/ab_')->assertOk()->assertSee('ab_cd')->assertDontSee('abxcd');
        $this->get('/admin/users/search/%25')->assertNotFound();
        $this->post('/admin/users/search', ['q' => 'a%'])->assertRedirect('/admin/users');
        $this->assertSame(['admin.user.search'], $this->auditActions());
    }

    public function test_detail_shows_state_logins_and_pastes(): void
    {
        $user = $this->makeUser();
        DB::insert("INSERT INTO login_attempts (username, user_id, ip_hash, outcome) VALUES ('alice_01', ?, decode(?, 'hex'), 'bad_credentials')", [$user->id, str_repeat('ab', 16)]);
        $mod = $this->staff();
        $this->signIn($mod);
        $this->get('/admin/users/alice_01')->assertOk()->assertSee($user->id)->assertSee('wrong password')->assertSee('private notes')->assertDontSee(self::bracket('ban *'), false);
        Http::assertSent(fn (Request $request): bool => str_contains($request->url(), '/users/'.$user->id.'/pastes') && $this->actorHeader($request) === 'user:'.$mod->id.':moderator');
        $this->get('/admin/users/nobody_here')->assertNotFound();
    }

    public function test_ban_bans_in_core_signs_out_and_audits(): void
    {
        Http::fake([self::CORE.'/mod/bans' => Http::response(['ban' => []], 201)]);
        $user = $this->makeUser();
        $session = $this->registerSession($user);
        $admin = $this->staff('admin', 'root_admin');
        $this->signIn($admin);
        $this->post('/admin/users/alice_01/ban', ['reason' => 'spam waves', 'confirm' => '1'])->assertStatus(303)->assertRedirect('/admin/users/alice_01');
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/mod/bans')
            && $request['kind'] === 'user' && $request['subject'] === $user->id && $request['reason'] === 'spam waves'
            && $this->actorHeader($request) === 'user:'.$admin->id.':admin');
        $user->refresh();
        $this->assertTrue($user->isBanned());
        $this->assertSame($admin->id, $user->banned_by);
        $this->assertNull($user->ban_reason);
        $this->assertSame('spam waves', app(Bans::class)->reasonOf($user));
        $sealed = (string) $this->dbValue("SELECT encode(ban_reason_sealed, 'hex') FROM users WHERE id = ?", [$user->id]);
        $this->assertStringStartsWith(bin2hex("DXS1\x01\x20\x02"), $sealed);
        $this->assertStringNotContainsString(bin2hex('spam waves'), $sealed);
        $this->assertSame(1, $user->ban_v);
        $this->assertSame(2, $user->directory_version);
        $directory = $this->serviceRequests('core', 'POST /users/directory');
        $this->assertCount(1, $directory);
        $this->assertSame('banned', self::bodyOf($directory[0])['state']);
        $this->assertSame('revoked', $this->sessionState($session['id']));
        $this->assertSame(['admin.ban.add'], $this->auditActions());
    }

    public function test_core_failure_leaves_the_user_untouched(): void
    {
        Http::fake([self::CORE.'/mod/bans' => Http::response(['error' => ['code' => 'internal', 'message' => 'x']], 500)]);
        $user = $this->makeUser();
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->post('/admin/users/alice_01/ban', ['reason' => 'spam', 'confirm' => '1'])->assertStatus(503);
        $this->assertFalse($user->refresh()->isBanned());
        $this->assertSame([], $this->auditActions());
    }

    public function test_unban_lifts_in_core_and_clears_the_ban(): void
    {
        Http::fake([self::CORE.'/mod/bans/lift-subject' => Http::response(['lifted' => 1])]);
        $admin = $this->staff('admin', 'root_admin');
        $user = $this->makeUser();
        User::query()->whereKey($user->id)->update(['banned_at' => CarbonImmutable::now(), 'banned_by' => $admin->id, 'ban_reason' => 'spam']);
        $this->signIn($admin);
        $this->post('/admin/users/alice_01/unban', ['reason' => 'appeal accepted', 'confirm' => '1'])->assertRedirect('/admin/users/alice_01');
        $this->assertFalse($user->refresh()->isBanned());
        $this->assertSame(['admin.ban.lift'], $this->auditActions());
    }

    public function test_admins_cannot_ban_or_demote_themselves(): void
    {
        $admin = $this->staff('admin', 'root_admin');
        $this->signIn($admin);
        $this->post('/admin/users/root_admin/ban', ['reason' => 'x', 'confirm' => '1'])->assertRedirect('/admin/users/root_admin');
        $this->post('/admin/users/root_admin/role', ['role' => 'user', 'confirm' => '1'])->assertRedirect('/admin/users/root_admin');
        $this->assertSame('admin', $admin->refresh()->role);
        $this->assertFalse($admin->isBanned());
        Http::assertNotSent(fn (Request $request): bool => $request->method() === 'POST');
        $this->get('/admin/users/root_admin')->assertOk()->assertSee($this->t('admin.users.yourself'));
    }

    /** @phpstan-impure */
    private function roleOf(User $user): string
    {
        return User::query()->findOrFail($user->id)->role;
    }

    public function test_role_change_signs_the_user_out_and_is_audited(): void
    {
        $user = $this->makeUser();
        $session = $this->registerSession($user);
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->post('/admin/users/alice_01/role', ['role' => 'moderator'])->assertRedirect('/admin/users/alice_01');
        $this->assertSame('user', $this->roleOf($user));
        $this->post('/admin/users/alice_01/role', ['role' => 'owner', 'confirm' => '1'])->assertRedirect('/admin/users/alice_01');
        $this->assertSame('user', $this->roleOf($user));
        $this->post('/admin/users/alice_01/role', ['role' => 'moderator', 'confirm' => '1'])->assertRedirect('/admin/users/alice_01');
        $this->assertSame('moderator', $this->roleOf($user));
        $this->assertSame('revoked', $this->sessionState($session['id']));
        $this->assertSame(['admin.user.role'], $this->auditActions());
        $this->assertEquals(['from' => 'user', 'to' => 'moderator', 'username' => 'alice_01'], $this->auditDetails());
    }
}

<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class AccessTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
            self::CORE.'/mod/reports?*' => Http::response(['items' => [], 'next' => null]),
            self::CORE.'/mod/flags?*' => Http::response(['items' => [], 'next' => null]),
            self::CORE.'/mod/appeals?*' => Http::response(['items' => [], 'next' => null]),
            'http://127.0.0.1:21095/healthz' => Http::response('ok'),
        ]);
    }

    public function test_guests_cannot_tell_that_the_panel_exists(): void
    {
        $this->get('/admin')->assertNotFound();
        $this->get('/admin/reports')->assertNotFound();
        $this->post('/admin/pastes/Ab3dE5gH9jK1/hide')->assertNotFound();
        $this->assertGuest();
    }

    public function test_plain_users_see_nothing(): void
    {
        $this->signIn($this->makeUser());
        $this->get('/admin')->assertNotFound();
        $this->get('/admin/reports')->assertNotFound();
        $this->post('/admin/pastes/Ab3dE5gH9jK1/hide', ['reason' => 'x', 'confirm' => '1'])->assertNotFound();
        Http::assertNotSent(fn (Request $request): bool => str_contains($request->url(), '/mod/'));
    }

    public function test_staff_without_two_factor_are_sent_to_enrol(): void
    {
        $this->signIn($this->makeUser('mod_one', 'moderator'), false);
        $this->get('/admin')->assertStatus(303)->assertRedirect('/account/2fa');
        $this->get('/account/2fa')->assertOk()->assertSee($this->t('account.notice.staff_needs_2fa'));
    }

    public function test_staff_must_pass_two_factor_in_this_session(): void
    {
        $this->signIn($this->staff(), false);
        $this->get('/admin')->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_staff_with_two_factor_reach_the_dashboard(): void
    {
        $this->signIn($this->staff());
        $this->get('/admin')->assertOk()->assertViewHas('isAdmin', false)->assertViewHas('counts', ['reports' => 12, 'flags' => 4, 'appeals' => 0, 'held' => 0, 'photos' => 0]);
        $this->get('/admin/numbers')->assertOk()->assertSee('48213');
    }

    public function test_admins_see_the_admin_sections(): void
    {
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->get('/admin')->assertOk()->assertViewHas('isAdmin', true);
    }

    public function test_banned_staff_are_signed_out(): void
    {
        $admin = $this->makeUser('root_admin', 'admin');
        $mod = $this->staff();
        $this->signIn($mod);
        User::query()->whereKey($mod->id)->update(['banned_at' => CarbonImmutable::now(), 'banned_by' => $admin->id, 'ban_reason' => 'abuse']);
        $this->actingAs($mod->refresh());
        $this->get('/admin')->assertRedirect('/login');
    }

    /** @return iterable<string, array{string, string}> */
    public static function adminOnly(): iterable
    {
        yield 'blocklist' => ['GET', '/admin/blocklist'];
        yield 'bans' => ['GET', '/admin/bans'];
        yield 'audit' => ['GET', '/admin/audit'];
        yield 'core audit' => ['GET', '/admin/audit/core'];
        yield 'verify' => ['POST', '/admin/audit/verify'];
        yield 'purge' => ['POST', '/admin/pastes/Ab3dE5gH9jK1/purge'];
        yield 'block' => ['POST', '/admin/pastes/Ab3dE5gH9jK1/block'];
        yield 'ban creator' => ['POST', '/admin/pastes/Ab3dE5gH9jK1/ban-creator'];
        yield 'ban user' => ['POST', '/admin/users/alice_01/ban'];
        yield 'unban user' => ['POST', '/admin/users/alice_01/unban'];
        yield 'role' => ['POST', '/admin/users/alice_01/role'];
        yield 'add blocklist' => ['POST', '/admin/blocklist'];
        yield 'lift ban' => ['POST', '/admin/bans/0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b/lift'];
    }

    #[DataProvider('adminOnly')]
    public function test_moderators_cannot_use_admin_routes(string $method, string $path): void
    {
        $this->makeUser();
        $this->signIn($this->staff());
        $response = $method === 'GET' ? $this->get($path) : $this->post($path, ['reason' => 'x', 'confirm' => '1', 'role' => 'admin']);
        $response->assertNotFound();
        Http::assertNotSent(fn (Request $request): bool => $request->method() === 'POST');
    }

    public function test_admin_destructive_actions_need_a_recent_password(): void
    {
        $this->makeUser();
        $this->signIn($this->staff('admin', 'root_admin'), true, false);
        foreach (['/admin/pastes/Ab3dE5gH9jK1/purge', '/admin/users/alice_01/ban', '/admin/users/alice_01/role', '/admin/blocklist'] as $path) {
            $this->post($path, ['reason' => 'x', 'confirm' => '1', 'role' => 'admin'])->assertStatus(303)->assertRedirect('/account/reauth');
        }
        Http::assertNotSent(fn (Request $request): bool => $request->method() === 'POST');
    }

    public function test_staff_calls_carry_the_signed_staff_actor(): void
    {
        $mod = $this->staff();
        $this->signIn($mod);
        $this->get('/admin')->assertOk();
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/mod/stats')
            && $this->actorHeader($request) === 'user:'.$mod->id.':moderator'
            && ($request->header('X-Doxland-Signature')[0] ?? '') !== '');
    }
}

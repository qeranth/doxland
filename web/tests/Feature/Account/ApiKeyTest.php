<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ApiKeyTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const KEY_ID = '0199a2e0-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const KEY = 'doxland_AbCdEfGhIjKlMnOpQrStUvWxYz012345';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_lists_the_actors_own_keys(): void
    {
        $user = $this->makeUser();
        Http::fake([self::CORE.'/account/api-keys' => Http::response(['items' => [[
            'id' => self::KEY_ID, 'name' => 'laptop <b>', 'prefix' => 'doxland_AbCd', 'created_at' => '2026-10-31T09:00:00Z', 'last_used_at' => null,
        ]]])]);
        $this->signIn($user);
        $this->get('/account/api-keys')->assertOk()->assertSee('doxland_AbCd')->assertSee('laptop &lt;b&gt;', false);
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/account/api-keys')
            && $this->actorHeader($request) === 'user:'.$user->id.':user'
            && ($request->header('X-Doxland-Actor-Name')[0] ?? '') === 'alice_01');
    }

    public function test_api_keys_never_carry_staff_roles_in_the_ui_flow(): void
    {
        $user = $this->staff('admin', 'root_admin');
        Http::fake([self::CORE.'/account/api-keys' => Http::response(['items' => []])]);
        $this->signIn($user);
        $this->get('/account/api-keys')->assertOk();
        Http::assertSent(fn (Request $request): bool => $this->actorHeader($request) === 'user:'.$user->id.':admin');
    }

    public function test_create_shows_the_key_exactly_once(): void
    {
        $user = $this->makeUser();
        Http::fake([
            self::CORE.'/account/api-keys' => Http::sequence()
                ->push(['api_key' => ['id' => self::KEY_ID, 'name' => 'laptop', 'prefix' => 'doxland_AbCd', 'created_at' => '2026-10-31T09:00:00Z', 'last_used_at' => null], 'key' => self::KEY], 201)
                ->push(['items' => []])
                ->push(['items' => []]),
        ]);
        $this->signIn($user);
        $this->post('/account/api-keys', ['name' => '  laptop  '])->assertStatus(303)->assertRedirect('/account/api-keys');
        Http::assertSent(fn (Request $request): bool => $request->method() === 'POST' && $request['name'] === 'laptop');
        $this->get('/account/api-keys')->assertOk()->assertSee(self::KEY);
        $this->get('/account/api-keys')->assertOk()->assertDontSee(self::KEY);
    }

    public function test_create_reports_the_limit(): void
    {
        Http::fake([self::CORE.'/account/api-keys' => Http::response(['error' => ['code' => 'limit_reached', 'message' => 'x']], 409)]);
        $this->signIn($this->makeUser());
        $this->post('/account/api-keys', ['name' => 'eleventh'])->assertRedirect('/account/api-keys');
        $this->assertSame($this->t('account.api_keys.limit_reached', ['max' => 10]), $this->errorFor('name'));
    }

    public function test_create_validates_the_name_before_calling_core(): void
    {
        $this->signIn($this->makeUser());
        foreach (['', str_repeat('n', 65), "two\nlines"] as $name) {
            $this->post('/account/api-keys', ['name' => $name])->assertRedirect('/account/api-keys');
        }
        Http::assertNotSent(fn (Request $request): bool => str_contains($request->url(), '/account/api-keys'));
    }

    public function test_revoking_another_users_key_is_refused_by_core_and_reported(): void
    {
        $user = $this->makeUser();
        Http::fake([self::CORE.'/account/api-keys/'.self::KEY_ID.'/revoke' => Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404)]);
        $this->signIn($user);
        $this->post('/account/api-keys/'.self::KEY_ID.'/revoke')->assertRedirect('/account/api-keys');
        $this->assertSame('that key does not exist or was already revoked.', $this->errorFor('key'));
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/revoke') && $this->actorHeader($request) === 'user:'.$user->id.':user');
    }

    public function test_revoke_and_create_need_a_recent_password(): void
    {
        $this->signIn($this->makeUser(), true, false);
        $this->post('/account/api-keys', ['name' => 'laptop'])->assertRedirect('/account/reauth');
        $this->post('/account/api-keys/'.self::KEY_ID.'/revoke')->assertRedirect('/account/reauth');
        Http::assertNotSent(fn (Request $request): bool => str_contains($request->url(), '/account/api-keys'));
    }

    public function test_malformed_ids_never_reach_core(): void
    {
        $this->signIn($this->makeUser());
        foreach (['/account/api-keys/0199A2E0-1C3D-7E5F-8A9B-0C1D2E3F4A5B/revoke', '/account/api-keys/..%2F..%2Fmod%2Fstats/revoke', '/account/api-keys/x/revoke'] as $path) {
            $this->assertContains($this->post($path)->getStatusCode(), [404, 405]);
        }
        Http::assertNotSent(fn (Request $request): bool => str_contains($request->url(), '/account/api-keys'));
    }
}

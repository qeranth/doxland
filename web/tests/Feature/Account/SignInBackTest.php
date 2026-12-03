<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class SignInBackTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_signing_in_from_a_page_returns_to_that_page(): void
    {
        $this->makeUser();
        $this->get('/login/back/p/Ab3dE5gH9jK1')->assertStatus(303)->assertRedirect('/login');
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])
            ->assertStatus(303)
            ->assertRedirect('/p/Ab3dE5gH9jK1');
        $this->assertAuthenticated();
    }

    public function test_a_signed_in_visitor_goes_straight_to_the_page(): void
    {
        $this->signIn($this->makeUser());
        $this->get('/login/back/u/alice_01')->assertStatus(303)->assertRedirect('/u/alice_01');
        $this->get('/login/back/contest/2026-w45')->assertStatus(303)->assertRedirect('/contest/2026-w45');
    }

    public function test_a_guest_sent_away_from_a_protected_page_signs_in_and_lands_back_on_it(): void
    {
        $this->makeUser();
        $first = $this->get('/account/sessions')->assertRedirect('/login/back/account/sessions');
        $this->assertSame([], $first->headers->getCookies());
        $this->get('/login/back/account/sessions')->assertStatus(303)->assertRedirect('/login')->assertCookie(config()->string('session.cookie'));
        $this->get('/login')->assertOk();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertStatus(303)->assertRedirect('/account/sessions');
        $this->assertAuthenticated();
    }

    public function test_writes_and_odd_paths_go_to_the_plain_sign_in_page(): void
    {
        $this->post('/account/password', [])->assertRedirect('/login');
        $this->get('/account/'.str_repeat('a', 220))->assertNotFound();
        $this->getJson('/inbox/count')->assertRedirect('/login');
        $this->get('/j/dm/conversations')->assertRedirect('/login');
    }

    public function test_only_plain_paths_of_this_site_are_remembered(): void
    {
        foreach (['/login/back/p/..', '/login/back/p/../admin', '/login/back/p/a%2F..%2Fx', '/login/back/.hidden', '/login/back/'.str_repeat('a', 201)] as $path) {
            $this->get($path)->assertNotFound();
            $this->assertNull(session('url.intended'), $path);
        }
        $this->get('/login/back/new')->assertRedirect('/login');
        $this->assertSame(url('/new'), session('url.intended'));
    }
}

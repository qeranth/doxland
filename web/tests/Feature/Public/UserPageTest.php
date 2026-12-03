<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Models\User;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Factory;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class UserPageTest extends TestCase
{
    use FakesCore;
    use RefreshDatabase;

    private function makeUser(string $username): User
    {
        $user = new User;
        $user->forceFill(['username' => $username, 'password' => 'tangerine-orbit-7731', 'role' => 'user', 'locale' => 'en'])->save();

        return $user->refresh();
    }

    public function test_profile_lists_public_pastes_of_the_user(): void
    {
        $user = $this->makeUser('alice_01');
        $this->core('GET /users/'.$user->id.'/pastes', Http::response(['items' => [self::paste(['title' => 'my notes'])], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $response = $this->get('/u/alice_01');
        $response->assertOk()->assertSee('<bdi>alice_01</bdi>', false)->assertSee('my notes')->assertSee('/u/alice_01/after/AbCdEfGhIjKlMnOpQr', false);
        $this->assertCount(1, $this->coreRequests('GET /users/'.$user->id.'/profile'));
        $response->assertDontSee($user->password, false);
        [$request] = $this->coreRequests('GET /users/'.$user->id.'/pastes');
        $this->assertStringEndsWith('?limit=50', $request->url());

        $this->get('/u/alice_01/after/AbCdEfGhIjKlMnOpQr')->assertOk()->assertSee(self::bracket($this->lang('common.lists.first')), false);
    }

    public function test_unknown_users_are_404_without_calling_core(): void
    {
        $this->get('/u/nobody_here')->assertNotFound();
        foreach ($this->app->make(Factory::class)->recorded() as [$request]) {
            $this->assertStringNotContainsString('/users/', $request->url());
        }
    }

    public function test_revoked_sessions_cannot_act_as_the_user_on_public_routes(): void
    {
        $user = $this->makeUser('bob_02');
        $this->actingAs($user)->post('/new', ['title' => 'x', 'content' => 'y', 'syntax' => 'text', 'expiry' => 'never', 'visibility' => 'public'])
            ->assertRedirect('/login');
        $this->assertSame([], $this->coreRequests('POST /pastes'));
        $this->assertGuest();
    }
}

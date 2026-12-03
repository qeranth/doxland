<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class OwnPastesTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_lists_own_pastes_including_private_ones(): void
    {
        $user = $this->makeUser();
        $cursor = str_repeat('Q', 40);
        Http::fake([self::CORE.'/users/'.$user->id.'/pastes*' => Http::response(['items' => [
            self::pasteJson(['id' => 'Priv4teP4ste', 'title' => 'my secret notes', 'visibility' => 'private', 'owner_id' => $user->id, 'owner_name' => 'alice_01']),
            self::pasteJson(['id' => 'Hidd3nP4ste1', 'title' => 'hidden one', 'status' => 'hidden', 'owner_id' => $user->id, 'owner_name' => 'alice_01']),
        ], 'next' => $cursor])]);
        $this->signIn($user);
        $this->get('/account/pastes')->assertOk()->assertSee('my secret notes')->assertSee('hidden one')->assertSee('/account/pastes/after/'.$cursor, false);
        Http::assertSent(fn (Request $request): bool => str_contains($request->url(), '/users/'.$user->id.'/pastes?limit=50')
            && $this->actorHeader($request) === 'user:'.$user->id.':user');

        $this->get('/account/pastes/after/'.$cursor)->assertOk();
        Http::assertSent(fn (Request $request): bool => str_contains($request->url(), 'after='.$cursor));
    }

    public function test_a_bad_cursor_is_a_404(): void
    {
        $user = $this->makeUser();
        Http::fake([self::CORE.'/users/*' => Http::response(['error' => ['code' => 'invalid_cursor', 'message' => 'x']], 400)]);
        $this->signIn($user);
        $this->get('/account/pastes/after/'.str_repeat('Z', 30))->assertNotFound();
        $this->get('/account/pastes/after/short')->assertNotFound();
    }
}

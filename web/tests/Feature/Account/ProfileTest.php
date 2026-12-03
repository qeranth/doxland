<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Models\User;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ProfileTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_profile_shows_the_account(): void
    {
        $this->signIn($this->makeUser());
        $response = $this->get('/account')->assertOk()->assertSee('alice_01');
        $blocks = $response->viewData('blocks');
        $this->assertIsArray($blocks);
        $this->assertSame(['pastes' => 0, 'saved' => 0, 'collections' => 0], $blocks['pastes']);
        $this->assertSame(['bio' => 'none', 'banner' => 'none'], $blocks['profile']);
        $this->assertSame(['linked' => false], $blocks['telegram']);
        $this->assertSame(['theme' => 'classic', 'themes' => ['classic', 'green'], 'shortcuts' => true], $response->viewData('prefs'));
    }

    public function test_locale_preference_is_saved_and_applied(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->post('/account/profile', ['locale' => 'tr'])->assertStatus(303)->assertRedirect('/account');
        $this->assertSame('tr', $this->localeOf($user));
        $this->actingAs(User::query()->findOrFail($user->id));
        $this->get('/account')->assertOk()->assertSee('lang="tr"', false);
        $this->post('/account/profile', ['locale' => 'xx'])->assertRedirect('/account');
        $this->assertSame('tr', $this->localeOf($user));
    }

    /** @phpstan-impure */
    private function localeOf(User $user): string
    {
        return User::query()->findOrFail($user->id)->locale;
    }
}

<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\AccountKeys;
use App\Http\Controllers\Account\RegisterController;
use App\Models\User;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Str;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class RegisterTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const CHALLENGE = 'v1.register.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTd0123456789abcdefghijklmnopqrstuvwxyzABC';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/pow/challenge' => Http::response(['challenge' => self::CHALLENGE, 'bits' => 18, 'expires_at' => '2026-10-31T09:10:00Z']),
        ]);
    }

    public function test_form_embeds_a_register_challenge(): void
    {
        $this->get('/register')
            ->assertOk()
            ->assertSee('data-pow-scope="register"', false)
            ->assertSee('data-pow-challenge="'.self::CHALLENGE.'"', false);
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/pow/challenge') && $this->actorHeader($request) === 'anon');
    }

    public function test_registration_without_pow_creates_and_signs_in(): void
    {
        $this->post('/register', $this->form('New_User'))->assertStatus(303)->assertRedirect('/account');
        $user = User::query()->where('username', 'new_user')->firstOrFail();
        $this->assertAuthenticatedAs($user);
        $this->assertSame('user', $user->role);
        $this->assertSame(2, $user->auth_scheme);
        $this->assertSame('', $this->dbValue('SELECT password FROM users WHERE id = ?', [$user->id]));
        $this->assertSame(self::vaultWrap(), app(AccountKeys::class)->wrapOf($user));
        $this->assertSame(1, DB::table('user_sessions')->where('user_id', $user->id)->count());
        $this->assertSame(1, $user->directory_version);
        $this->post('/logout');
        $this->post('/login', ['username' => 'new_user', 'password_proof' => self::proof()])->assertRedirect('/account');
    }

    public function test_registration_pushes_the_account_into_the_directory(): void
    {
        $this->coreService('POST /users/directory', Http::response(['applied' => true, 'version' => 1]));
        $this->post('/register', $this->form('dir_user'))->assertRedirect('/account');
        $user = User::query()->where('username', 'dir_user')->firstOrFail();
        $sent = $this->serviceRequests('core', 'POST /users/directory');
        $this->assertCount(1, $sent);
        $this->assertSame('service:directory', $this->actorHeader($sent[0]));
        $this->assertSame('-', $this->headerOf($sent[0], 'X-Doxland-Client-Ip'));
        $body = self::bodyOf($sent[0]);
        $this->assertSame(['user_id' => $user->id, 'username' => 'dir_user', 'role' => 'user', 'state' => 'active', 'joined_at' => $user->created_at->utc()->format('Y-m-d\TH:i:s\Z'), 'version' => 1], $body);
        $this->assertSame(1, $user->refresh()->directory_synced);
    }

    public function test_a_password_never_reaches_the_server_and_keys_and_the_reset_notice_are_required(): void
    {
        $cases = [
            ['username' => 'new_user', 'password' => self::PASSWORD, 'password_confirmation' => self::PASSWORD, 'no_reset' => '1'],
            ['username' => 'new_user', 'password_proof' => self::proof(), 'no_reset' => '1'],
            ['username' => 'new_user', 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1'],
            ['username' => 'new_user', 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap()],
            ['username' => 'new_user', 'password_proof' => self::proof().'A', 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1'],
            ['username' => 'new_user', 'password_proof' => self::proof(), 'vault_wrap' => AccountKeys::encode(str_repeat("\x02", 65)), 'no_reset' => '1'],
        ];
        foreach ($cases as $index => $case) {
            $this->withServerVariables(['REMOTE_ADDR' => '198.51.100.'.($index + 1)]);
            $this->post('/register', $case)->assertRedirect('/register');
        }
        $this->assertSame(0, User::query()->count());
        $this->assertNotNull($this->errorFor('password'));
    }

    public function test_usernames_are_unique_case_insensitively(): void
    {
        $this->makeUser('alice_01');
        $this->post('/register', $this->form('ALICE_01'))->assertRedirect('/register');
        $this->assertSame($this->t('account.errors.username_taken'), $this->errorFor('username'));
        $this->assertGuest();
    }

    public function test_reserved_malformed_and_retired_usernames_are_refused(): void
    {
        DB::insert('INSERT INTO retired_usernames (username) VALUES (?)', ['gone_user']);
        $cases = ['Admin' => $this->t('account.errors.username_reserved'), 'ab' => $this->t('account.errors.username_format'), 'bad-name' => $this->t('account.errors.username_format'), 'gone_user' => $this->t('account.errors.username_taken')];
        foreach ($cases as $name => $message) {
            $this->flushSession();
            $this->withServerVariables(['REMOTE_ADDR' => '198.51.100.'.random_int(1, 250)]);
            $this->post('/register', $this->form($name))->assertRedirect('/register');
            $this->assertSame($message, $this->errorFor('username'), $name);
        }
        $this->assertSame(0, User::query()->count());
    }

    public function test_without_pow_only_two_attempts_per_hour(): void
    {
        $this->post('/register', $this->form('first_one'))->assertRedirect('/account');
        $this->post('/logout');
        $this->post('/register', $this->form('second_one'))->assertRedirect('/account');
        $this->post('/logout');
        $this->post('/register', $this->form('third_one'))->assertRedirect('/register');
        $this->assertSame($this->t('account.register.throttled', ['minutes' => 60]), $this->errorFor('register'));
        $this->assertNull(User::query()->where('username', 'third_one')->first());
    }

    public function test_a_valid_pow_is_verified_by_core_and_allows_more_attempts(): void
    {
        Http::fake([self::CORE.'/pow/verify' => Http::response(['valid' => true])]);
        for ($i = 0; $i < 5; $i++) {
            $this->post('/register', $this->form('pow_user_'.$i) + ['pow_challenge' => self::CHALLENGE, 'pow_nonce' => '11376'])->assertRedirect('/account');
            $this->post('/logout');
        }
        $this->post('/register', $this->form('pow_user_9') + ['pow_challenge' => self::CHALLENGE, 'pow_nonce' => '11376'])->assertRedirect('/register');
        Http::assertSent(function (Request $request): bool {
            return str_ends_with($request->url(), '/pow/verify')
                && $request['scope'] === 'register'
                && $request['challenge'] === self::CHALLENGE
                && $request['nonce'] === '11376'
                && $this->actorHeader($request) === 'anon';
        });
    }

    public function test_a_rejected_pow_creates_nothing(): void
    {
        Http::fake([self::CORE.'/pow/verify' => Http::response(['error' => ['code' => 'pow_invalid', 'message' => 'x']], 422)]);
        $this->post('/register', $this->form('pow_user') + ['pow_challenge' => self::CHALLENGE, 'pow_nonce' => '1'])->assertRedirect('/register');
        $this->assertSame($this->t('account.register.pow_invalid'), $this->errorFor('pow'));
        $this->assertSame(0, User::query()->count());
    }

    public function test_a_malformed_pow_is_never_a_silent_fallback(): void
    {
        $this->post('/register', $this->form('pow_user') + ['pow_challenge' => 'v1.paste.18.x', 'pow_nonce' => 'abc'])->assertRedirect('/register');
        $this->assertNotNull($this->errorFor('pow'));
        $this->assertSame(0, User::query()->count());
        Http::assertNotSent(fn (Request $request): bool => str_ends_with($request->url(), '/pow/verify'));
    }

    public function test_the_account_id_is_issued_by_the_form_and_must_come_back_unchanged(): void
    {
        $html = $this->get('/register')->assertOk()->getContent();
        $id = session(RegisterController::PENDING_ID);
        $this->assertIsString($id);
        $this->assertMatchesRegularExpression('/\A[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\z/', $id);
        $this->assertStringContainsString('<input type="hidden" name="user_id" value="'.$id.'">', (string) $html);
        $this->get('/register')->assertSee('value="'.$id.'"', false);
        $other = mb_strtolower((string) Str::uuid7());
        $this->post('/register', ['username' => 'swapped', 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1', 'user_id' => $other])
            ->assertRedirect('/register');
        $this->assertSame(0, User::query()->count());
        $this->post('/register', ['username' => 'kept_id', 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1', 'user_id' => $id])
            ->assertRedirect('/account');
        $this->assertSame($id, User::query()->where('username', 'kept_id')->firstOrFail()->id);
        $this->assertNull(session(RegisterController::PENDING_ID));
    }

    /** @return array<string, string> */
    private function form(string $username): array
    {
        $id = mb_strtolower((string) Str::uuid7());
        $this->withSession([RegisterController::PENDING_ID => $id]);

        return ['username' => $username, 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1', 'user_id' => $id];
    }
}

<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\AccountEraser;
use App\Auth\AdminAudit;
use App\Auth\ClientIp;
use App\Models\User;
use App\Pay\Data\PayEraseCheck;
use App\Support\Clock;
use App\Support\Deadline;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Client\Request;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class DeleteAccountTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    /** @return array<string, int|bool> */
    private static function erase(int $deleted, int $left, bool $done): array
    {
        return [
            'pastes_deleted' => $deleted, 'pastes_left' => $left, 'comments_deleted' => $done ? 4 : 0, 'collections_deleted' => $done ? 1 : 0,
            'bookmarks_deleted' => $done ? 2 : 0, 'appeals_closed' => 0, 'api_keys_revoked' => $done ? 1 : 0, 'done' => $done,
        ];
    }

    public function test_erases_in_batches_through_core_then_deletes_and_retires_the_name(): void
    {
        $user = $this->makeUser();
        $this->enableTotp($user);
        $this->registerSession($user);
        Http::fake([
            self::CORE.'/account/erase' => Http::sequence()
                ->push(self::erase(500, 120, false))
                ->push(self::erase(120, 0, true)),
        ]);
        $this->signIn($user);
        $this->get('/account/delete')->assertOk();
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertStatus(303)->assertRedirect('/');

        $this->assertGuest();
        $this->assertNull(User::query()->find($user->id));
        $this->assertSame(0, DB::table('user_sessions')->count());
        $this->assertSame(0, DB::table('user_totp')->count());
        $this->assertSame(1, DB::table('retired_usernames')->where('username', 'alice_01')->count());
        $calls = 0;
        Http::assertSent(function (Request $request) use (&$calls): bool {
            if (str_ends_with($request->url(), '/account/erase')) {
                $calls++;
                $this->assertSame(['batch' => AccountEraser::BATCH], json_decode($request->body(), true));
                $this->assertStringStartsWith('user:', $this->actorHeader($request));
            }

            return true;
        });
        $this->assertSame(2, $calls);
        Http::assertNotSent(static fn (Request $request): bool => str_contains($request->url(), '/pastes/') || str_contains($request->url(), '/api-keys'));

        $this->post('/register', ['username' => 'alice_01', 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1'])->assertRedirect('/register');
        $this->assertSame($this->t('account.errors.username_taken'), $this->errorFor('username'));
    }

    public function test_core_pay_and_tg_are_erased_in_order_before_the_user_row(): void
    {
        $user = $this->makeUser();
        Http::fake([self::CORE.'/account/erase' => Http::response(self::erase(3, 0, true))]);
        $this->signIn($user);
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/');
        $this->assertNull(User::query()->find($user->id));
        $order = [];
        foreach ($this->app->make(Factory::class)->recorded() as [$request]) {
            $path = (string) parse_url($request->url(), PHP_URL_PATH);
            if ($request->method() === 'POST') {
                $order[] = parse_url($request->url(), PHP_URL_PORT).' '.$path;
            }
        }
        $this->assertSame([
            '21091 /internal/v1/account/erase',
            '21100 /internal/v1/accounts/'.$user->id.'/erase',
            '21110 /internal/v1/users/'.$user->id.'/erase',
        ], $order);
        $this->assertSame('-', $this->serviceRequests('pay', 'POST /accounts/'.$user->id.'/erase')[0]->header('X-Doxland-Client-Ip')[0]);
    }

    public function test_a_pending_payment_blocks_deletion_before_anything_is_erased(): void
    {
        $user = $this->makeUser();
        $this->pay('GET /accounts/'.$user->id.'/erase-check', Http::response(['blocking' => true, 'credit_cents' => 1250, 'open_orders' => 1]));
        $this->signIn($user);
        $response = $this->get('/account/delete')->assertOk()->assertViewHas('blocked', 'payments.pending');
        $check = $response->viewData('eraseCheck');
        $this->assertInstanceOf(PayEraseCheck::class, $check);
        $this->assertSame(1250, $check->creditCents);
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/account/delete')->assertSessionHasErrors('delete');
        $this->assertNotNull(User::query()->find($user->id));
        Http::assertNotSent(static fn (Request $request): bool => str_ends_with($request->url(), '/account/erase'));
    }

    public function test_a_failing_pay_or_tg_erase_keeps_the_user_row_and_resumes(): void
    {
        $user = $this->makeUser();
        Http::fake([self::CORE.'/account/erase' => Http::response(self::erase(0, 0, true))]);
        $this->pay('POST /accounts/'.$user->id.'/erase', Http::sequence()
            ->push(['error' => ['code' => 'payment_pending', 'message' => 'x']], 409)
            ->push('', 204)
            ->push('', 204));
        $this->tg('POST /users/'.$user->id.'/erase', Http::sequence()->push('', 500)->push('', 204));
        $this->signIn($user);
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/account/delete')->assertSessionHasErrors('delete');
        $this->assertNotNull(User::query()->find($user->id));
        $this->assertSame([], $this->serviceRequests('tg', 'POST /users/'.$user->id.'/erase'));
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/account/delete')->assertSessionHasErrors('delete');
        $this->assertNotNull(User::query()->find($user->id));
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/');
        $this->assertNull(User::query()->find($user->id));
        $this->assertCount(3, $this->serviceRequests('pay', 'POST /accounts/'.$user->id.'/erase'));
        $this->assertCount(2, $this->serviceRequests('tg', 'POST /users/'.$user->id.'/erase'));
    }

    public function test_rate_limited_erase_keeps_the_account_and_reports_progress(): void
    {
        $user = $this->makeUser();
        Http::fake([
            self::CORE.'/account/erase' => Http::sequence()
                ->push(self::erase(500, 10, false))
                ->push(['error' => ['code' => 'rate_limited', 'message' => 'x', 'retry_after' => 120]], 429),
        ]);
        $this->signIn($user);
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/account/delete');
        $this->assertSame($this->t('account.delete.in_progress', ['deleted' => 500, 'minutes' => 2]), $this->errorFor('delete'));
        $this->assertNotNull(User::query()->find($user->id));
        $this->assertAuthenticatedAs($user);
        $this->get('/account/delete')->assertViewHas('erased', ['pastes' => 500, 'done' => false]);
    }

    public function test_a_stuck_or_malformed_erase_never_deletes_the_user(): void
    {
        $user = $this->makeUser();
        Http::fake([self::CORE.'/account/erase' => Http::sequence()
            ->push(self::erase(0, 3, false))
            ->push(self::erase(1, 2, true))
            ->push(['error' => ['code' => 'forbidden', 'message' => 'x']], 403)]);
        $this->signIn($user);
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/account/delete');
        $this->assertNotNull(User::query()->find($user->id));
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertStatus(503);
        $this->assertNotNull(User::query()->find($user->id));
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertStatus(403);
        $this->assertNotNull(User::query()->find($user->id));
    }

    public function test_deletion_stops_before_the_request_deadline_and_resumes_later(): void
    {
        $user = $this->makeUser();
        Http::fake([self::CORE.'/account/erase' => Http::response(self::erase(500, 0, true))]);
        $this->signIn($user);
        $this->freezeTime();
        $this->withHeader(Deadline::HEADER, (string) (Clock::nowMs() + AccountEraser::DEADLINE_RESERVE_MS + Deadline::MARGIN_MS - 1))
            ->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])
            ->assertRedirect('/account/delete');
        $this->assertSame($this->t('account.delete.in_progress', ['deleted' => 0, 'minutes' => 1]), $this->errorFor('delete'));
        Http::assertNotSent(static fn (ClientRequest $request): bool => str_contains($request->url(), '/account/erase'));
        $this->assertNotNull(User::query()->find($user->id));
    }

    public function test_confirmation_is_required(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->post('/account/delete', ['username' => 'alice_01'])->assertRedirect('/account/delete');
        $this->post('/account/delete', ['username' => 'bob_02', 'confirm' => '1'])->assertRedirect('/account/delete');
        $this->assertNotNull(User::query()->find($user->id));
        Http::assertNotSent(fn (Request $request): bool => str_contains($request->url(), '/account/erase'));
    }

    public function test_staff_and_accounts_with_moderation_history_cannot_be_deleted(): void
    {
        $mod = $this->staff();
        $this->signIn($mod);
        $this->get('/account/delete')->assertOk()->assertSee($this->t('account.delete.blocked_staff'));
        $this->post('/account/delete', ['username' => 'mod_one', 'confirm' => '1'])->assertRedirect('/account/delete');
        $this->assertNotNull(User::query()->find($mod->id));

        $former = $this->makeUser('former_mod');
        app(AdminAudit::class)->append($former, 'admin.paste.hide', 'paste', 'Ab3dE5gH9jK1', [], ClientIp::hashOf('127.0.0.1'));
        $this->signIn($former);
        $this->post('/account/delete', ['username' => 'former_mod', 'confirm' => '1'])->assertRedirect('/account/delete');
        $this->assertNotNull(User::query()->find($former->id));
    }

    public function test_deletion_needs_a_recent_password(): void
    {
        $this->signIn($this->makeUser(), true, false);
        $this->get('/account/delete')->assertRedirect('/account/reauth');
        $this->post('/account/delete', ['username' => 'alice_01', 'confirm' => '1'])->assertRedirect('/account/reauth');
    }
}

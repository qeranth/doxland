<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Core\Data\Restriction;
use App\Jobs\FreezePayments;
use App\Jobs\UnfreezePayments;
use App\Models\User;
use App\Pay\Data\PayAccount;
use App\Pay\PayClient;
use App\Pay\PayUnavailable;
use App\Telegram\Data\TgLink;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Bus;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\PayFixtures;
use Tests\TestCase;

final class RanksChannelAdminTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private User $admin;

    private string $secret;

    private User $subject;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
            self::CORE.'/mod/notes*' => Http::response(['items' => [], 'next' => null]),
            self::CORE.'/users/*/pastes*' => Http::response(['items' => [], 'next' => null]),
        ]);
        $this->admin = $this->makeUser('qa_admin', 'admin');
        $this->secret = $this->enableTotp($this->admin);
        $this->subject = $this->makeUser('zoe_writes');
    }

    private function code(): string
    {
        $this->travel(31)->seconds();

        return $this->totpCode($this->secret);
    }

    public function test_the_user_page_shows_rank_link_and_restriction_from_each_service(): void
    {
        $this->signIn($this->admin);
        $this->coreService('POST /ranks/lookup', Http::response(['ranks' => [$this->subject->id => 'elite']]));
        $this->pay('GET /admin/accounts/'.$this->subject->id, Http::response(['account' => PayFixtures::account(['rank' => 'rich'])]));
        $this->tg('GET /links/'.$this->subject->id, Http::response(PayFixtures::link(['hidden' => true, 'handle_shown' => false])));
        $this->coreService('GET /mod/channel/users/'.$this->subject->id, Http::response(['restriction' => [
            'id' => PayFixtures::UUID_A, 'user_id' => $this->subject->id, 'reason' => 'flooding', 'created_by' => $this->admin->id,
            'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => null, 'lifted_at' => null, 'lifted_by' => null,
        ]]));
        $response = $this->get('/admin/users/zoe_writes')->assertOk()->assertViewHas('subjectRank', 'elite');
        $account = $response->viewData('payAccount');
        $link = $response->viewData('telegramLink');
        $restriction = $response->viewData('channelRestriction');
        $this->assertInstanceOf(PayAccount::class, $account);
        $this->assertInstanceOf(TgLink::class, $link);
        $this->assertInstanceOf(Restriction::class, $restriction);
        $this->assertSame('rich', $account->rank);
        $this->assertTrue($link->hidden);
        $this->assertSame('flooding', $restriction->reason);
        $this->get('/admin/users')->assertOk()->assertViewHas('ranks', []);
        $this->coreService('POST /ranks/lookup', Http::response(['ranks' => [$this->subject->id => 'elite', $this->admin->id => null]]));
        $this->get('/admin/users')->assertOk()->assertViewHas('ranks', [$this->subject->id => 'elite', $this->admin->id => null]);
    }

    public function test_moderators_never_load_payment_accounts_and_outages_degrade_to_nothing(): void
    {
        $this->signIn($this->staff());
        $this->tg('GET /links/'.$this->subject->id, Http::response('', 500));
        $this->get('/admin/users/zoe_writes')->assertOk()->assertViewHas('payAccount', null)->assertViewHas('telegramLink', null);
        $this->assertSame([], $this->serviceRequests('pay', 'GET /admin/accounts/'.$this->subject->id));
    }

    public function test_setting_a_rank_is_an_audited_money_action(): void
    {
        $this->signIn($this->admin);
        $this->pay('POST /admin/accounts/'.$this->subject->id.'/rank', Http::sequence()->push(['ok' => true])->push(['error' => ['code' => 'no_change', 'message' => 'x']], 409));
        $this->post('/admin/users/zoe_writes/rank', ['rank' => 'gold', 'reason' => 'r', 'confirm' => '1'])->assertSessionHasErrors('action');
        $this->post('/admin/users/zoe_writes/rank', ['rank' => 'elite', 'reason' => 'gift', 'confirm' => '1', 'code' => '123456'])->assertSessionHasErrors('code');
        $this->post('/admin/users/zoe_writes/rank', ['rank' => 'elite', 'reason' => 'gift', 'confirm' => '1', 'code' => $this->code()])->assertSessionHas('notice.type', 'ok');
        $this->post('/admin/users/zoe_writes/rank', ['rank' => 'elite', 'reason' => 'gift', 'confirm' => '1', 'code' => $this->code()])->assertSessionHasErrors('action');
        $sent = $this->serviceRequests('pay', 'POST /admin/accounts/'.$this->subject->id.'/rank');
        $this->assertCount(2, $sent);
        $this->assertSame(['rank' => 'elite', 'reason' => 'gift'], self::bodyOf($sent[0]));
        $this->assertSame(['admin.pay.rank.set'], $this->auditActions());
        $this->assertSame(['rank' => 'elite', 'reason' => 'gift', 'username' => 'zoe_writes'], $this->auditDetails());
    }

    public function test_an_admin_unlink_carries_the_reason_and_is_audited(): void
    {
        $this->signIn($this->admin);
        $this->tg('POST /links/'.$this->subject->id.'/unlink', Http::sequence()->push('', 204)->push(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->post('/admin/users/zoe_writes/telegram/unlink', ['reason' => 'owner request'])->assertSessionHasErrors('action');
        $this->post('/admin/users/zoe_writes/telegram/unlink', ['reason' => 'owner request', 'confirm' => '1', 'code' => $this->code()])->assertSessionHas('notice.type', 'ok');
        $this->post('/admin/users/zoe_writes/telegram/unlink', ['reason' => 'owner request', 'confirm' => '1', 'code' => $this->code()])->assertSessionHasErrors('action');
        $this->assertSame(['reason' => 'owner request'], self::bodyOf($this->serviceRequests('tg', 'POST /links/'.$this->subject->id.'/unlink')[0]));
        $this->assertSame(['admin.tg.link.remove'], $this->auditActions());
    }

    public function test_staff_restrict_and_lift_channel_restrictions(): void
    {
        $moderator = $this->staff();
        $this->signIn($moderator);
        CarbonImmutable::setTestNow('2026-11-03 09:00:00');
        $restriction = ['id' => PayFixtures::UUID_A, 'user_id' => $this->subject->id, 'reason' => 'flood', 'created_by' => $moderator->id,
            'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => '2026-11-10T09:00:00Z', 'lifted_at' => null, 'lifted_by' => null];
        $this->coreService('POST /mod/channel/restrictions', Http::sequence()->push(['restriction' => $restriction], 201)->push(['error' => ['code' => 'duplicate', 'message' => 'x']], 409));
        $this->post('/admin/users/zoe_writes/channel/restrict', ['reason' => 'flood', 'expires' => '2y', 'confirm' => '1'])->assertSessionHasErrors('action');
        $this->post('/admin/users/zoe_writes/channel/restrict', ['reason' => 'flood', 'expires' => '1w', 'confirm' => '1'])->assertSessionHas('notice.type', 'ok');
        $this->post('/admin/users/zoe_writes/channel/restrict', ['reason' => 'flood', 'expires' => 'never', 'confirm' => '1'])->assertSessionHasErrors('action');
        $sent = $this->serviceRequests('core', 'POST /mod/channel/restrictions');
        $this->assertSame(['user_id' => $this->subject->id, 'reason' => 'flood', 'expires_at' => '2026-11-10T09:00:00Z'], self::bodyOf($sent[0]));
        $this->assertNull(self::bodyOf($sent[1])['expires_at']);

        $this->coreService('GET /mod/channel/users/'.$this->subject->id, Http::response(['restriction' => $restriction]));
        $this->coreService('POST /mod/channel/restrictions/'.PayFixtures::UUID_A.'/lift', Http::response(['restriction' => $restriction]));
        $this->post('/admin/users/zoe_writes/channel/unrestrict', ['reason' => 'calm now', 'confirm' => '1'])->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['admin.channel.restrict', 'admin.channel.unrestrict'], $this->auditActions());
    }

    public function test_the_announcement_log_and_suppression_are_staff_pages(): void
    {
        $this->signIn($this->staff());
        $this->tg('GET /channel/announcements', Http::response(['items' => [PayFixtures::announcement(), PayFixtures::announcement(['paste_id' => 'Gone00000001', 'state' => 'retracted', 'reason' => 'gone', 'final_at' => '2026-11-03T10:00:00Z'])], 'next' => 'CursorCursorCursor01']));
        Http::fake([
            self::CORE.'/pastes/Ab3dE5gH9jK1/meta' => Http::response(['paste' => self::pasteJson(), 'viewer' => ['owner' => false, 'unlocked' => true]]),
            self::CORE.'/pastes/Gone00000001/meta' => Http::response(['error' => ['code' => 'gone', 'message' => 'x', 'reason' => 'owner']], 410),
        ]);
        $response = $this->get('/admin/channel')->assertOk()->assertViewHas('next', 'http://127.0.0.1/admin/channel/after/CursorCursorCursor01');
        $pastes = $response->viewData('pastes');
        $this->assertIsArray($pastes);
        $this->assertNull($pastes['Gone00000001']);
        $this->get('/admin/channel/state/live')->assertOk()->assertViewHas('state', 'live');
        $this->get('/admin/channel/state/boosted')->assertNotFound();
        $this->get('/admin/channel/after/CursorCursorCursor01')->assertOk();
        $this->assertStringContainsString('after=CursorCursorCursor01', $this->serviceRequests('tg', 'GET /channel/announcements')[2]->url());

        $this->coreService('POST /mod/channel/pastes/Ab3dE5gH9jK1/suppress', Http::sequence()->push(['suppressed' => true])->push(['error' => ['code' => 'duplicate', 'message' => 'x']], 409));
        $this->post('/admin/channel/pastes/Ab3dE5gH9jK1/suppress', ['reason' => 'dox'])->assertSessionHasErrors('action');
        $this->post('/admin/channel/pastes/Ab3dE5gH9jK1/suppress', ['reason' => 'dox', 'confirm' => '1'])->assertRedirect('/admin/pastes/Ab3dE5gH9jK1')->assertSessionHas('notice.type', 'ok');
        $this->post('/admin/channel/pastes/Ab3dE5gH9jK1/suppress', ['reason' => 'dox', 'confirm' => '1'])->assertSessionHasErrors('action');
        $this->assertSame(['admin.channel.suppress'], $this->auditActions());
    }

    public function test_verify_checks_all_four_chains_and_fails_closed_without_pay(): void
    {
        $this->signIn($this->admin);
        Http::fake([self::CORE.'/mod/audit/verify' => Http::response(['ok' => true, 'checked' => 4, 'first_bad_seq' => null])]);
        $this->pay('POST /admin/audit/verify', Http::response('', 503));
        $this->tg('POST /audit/verify', Http::response(['ok' => false, 'checked' => 9, 'first_bad_seq' => 7]));
        $this->post('/admin/audit/verify')->assertRedirect('/admin/audit')->assertSessionHas('notice.type', 'error');
        $result = session('doxland.audit_result');
        $this->assertIsArray($result);
        $this->assertTrue($result['web_ok']);
        $this->assertTrue($result['core_ok']);
        $this->assertFalse($result['pay_ok']);
        $this->assertSame(7, $result['tg_bad']);
        $this->assertSame(['admin.audit.verify'], $this->auditActions());
    }

    public function test_a_ban_and_an_unban_freeze_and_unfreeze_payments_through_the_queue(): void
    {
        Bus::fake([FreezePayments::class, UnfreezePayments::class]);
        $this->signIn($this->admin);
        Http::fake([self::CORE.'/mod/bans' => Http::response(['ban' => ['id' => PayFixtures::UUID_A]], 201), self::CORE.'/mod/bans/lift-subject' => Http::response(['lifted' => 1])]);
        $this->post('/admin/users/zoe_writes/ban', ['reason' => 'spam', 'confirm' => '1'])->assertSessionHas('notice.type', 'ok');
        Bus::assertDispatched(FreezePayments::class, fn (FreezePayments $job): bool => $job->userId === $this->subject->id && $job->reason === 'spam' && $job->adminUsername === 'qa_admin');
        $this->post('/admin/users/zoe_writes/unban', ['reason' => 'appeal', 'confirm' => '1'])->assertSessionHas('notice.type', 'ok');
        Bus::assertDispatched(UnfreezePayments::class, fn (UnfreezePayments $job): bool => $job->userId === $this->subject->id && $job->reason === 'appeal');
    }

    public function test_freeze_jobs_follow_the_current_ban_state_and_retry_with_backoff(): void
    {
        $job = new FreezePayments($this->subject->id, $this->admin->id, 'qa_admin', 'spam');
        $this->assertSame(50, $job->tries);
        $this->assertSame([5, 10, 20, 40, 80, 160, 320, 600], $job->backoff());
        $job->handle($this->app->make(PayClient::class));
        $this->assertSame([], $this->serviceRequests('pay', 'POST /accounts/'.$this->subject->id.'/freeze'));

        DB::update('UPDATE users SET banned_at = now(), banned_by = ?, ban_reason = ? WHERE id = ?', [$this->admin->id, 'spam', $this->subject->id]);
        $job->handle($this->app->make(PayClient::class));
        [$request] = $this->serviceRequests('pay', 'POST /accounts/'.$this->subject->id.'/freeze');
        $this->assertSame(['reason' => 'spam'], self::bodyOf($request));
        $this->assertSame('user:'.$this->admin->id.':admin', $request->header('X-Doxland-Actor')[0]);
        (new UnfreezePayments($this->subject->id, $this->admin->id, 'qa_admin', 'appeal'))->handle($this->app->make(PayClient::class));
        $this->assertSame([], $this->serviceRequests('pay', 'POST /accounts/'.$this->subject->id.'/unfreeze'));

        $this->pay('POST /accounts/'.$this->subject->id.'/freeze', Http::response('', 500));
        $this->expectException(PayUnavailable::class);
        $job->handle($this->app->make(PayClient::class));
    }
}

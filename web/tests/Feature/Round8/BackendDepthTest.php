<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Throttle;
use App\Core\Actor;
use App\Core\Admin\AccountApi;
use App\Core\Admin\Moderation;
use App\Core\Admin\UserPastes;
use App\Core\CollectionApi;
use App\Core\CoreFailure;
use App\Core\CrewsApi;
use App\Core\DiscoveryApi;
use App\Core\GroupsApi;
use App\Core\MediaApi;
use App\Core\Profiles;
use App\Support\DatabaseUnavailable;
use Closure;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Database\QueryException;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class BackendDepthTest extends TestCase
{
    use FakesCore;

    private const STAFF_ID = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b6c';

    /** @param Closure(): mixed $call */
    private function refused(Closure $call, string $kind): void
    {
        try {
            $call();
            $this->fail('accepted: '.$kind);
        } catch (InvalidArgumentException|CoreFailure $exception) {
            $this->assertSame($kind, $exception instanceof CoreFailure ? 'not_found' : 'invalid');
        }
    }

    public function test_every_web_query_is_bounded_and_a_timeout_reads_as_unavailable(): void
    {
        $options = config('database.connections.pgsql.server_options');
        $this->assertSame(['statement_timeout' => '10s', 'lock_timeout' => '3s', 'idle_in_transaction_session_timeout' => '30s'], $options);
        $this->assertSame('doxland-web', config('database.connections.pgsql.application_name'));
        $this->assertSame('10s', DB::scalar('SHOW statement_timeout'));
        $this->assertSame('3s', DB::scalar('SHOW lock_timeout'));
        DB::statement('SET statement_timeout = 50');
        try {
            DB::select('SELECT pg_sleep(0.5)');
            $this->fail('the statement ran past its timeout');
        } catch (QueryException $exception) {
            $this->assertTrue(DatabaseUnavailable::matches($exception));
            $this->assertSame('57014', DatabaseUnavailable::state($exception));
        } finally {
            DB::statement('SET statement_timeout = \'10s\'');
        }
        $this->assertNull(DatabaseUnavailable::state(new InvalidArgumentException('x')));
    }

    public function test_the_moderation_adapter_refuses_malformed_ids_actions_decisions_and_reasons_before_core(): void
    {
        $mod = app(Moderation::class);
        $staff = Actor::user(self::STAFF_ID, 'admin', 'root_admin', '127.0.0.1');
        $this->refused(static fn () => $mod->paste($staff, '../etc'), 'not_found');
        $this->refused(static fn () => $mod->pasteAction($staff, 'AbCdEf123456', 'explode', ['reason' => 'x']), 'invalid');
        $this->refused(static fn () => $mod->pasteAction($staff, 'AbCdEf123456', 'hide', ['reason' => '']), 'invalid');
        $this->refused(static fn () => $mod->pasteAction($staff, 'AbCdEf123456', 'hide', ['reason' => str_repeat('r', Moderation::REASON_MAX + 1)]), 'invalid');
        $this->refused(static fn () => $mod->pasteAction($staff, 'AbCdEf123456', 'hide', ['reason' => "bad\x07bell"]), 'invalid');
        $this->refused(static fn () => $mod->commentAction($staff, 'not-a-uuid', 'hide', 'spam'), 'not_found');
        $this->refused(static fn () => $mod->commentAction($staff, self::STAFF_ID, 'pin', 'spam'), 'invalid');
        $this->refused(static fn () => $mod->resolveReport($staff, self::STAFF_ID, 'closed', ''), 'invalid');
        $this->refused(static fn () => $mod->resolveFlag($staff, self::STAFF_ID, 'resolved', ''), 'invalid');
        $this->refused(static fn () => $mod->decideAppeal($staff, self::STAFF_ID, 'maybe', ''), 'invalid');
        $this->refused(static fn () => $mod->resolveReport($staff, self::STAFF_ID, 'resolved', str_repeat('n', Moderation::NOTE_MAX + 1)), 'invalid');
        $this->refused(static fn () => $mod->removeRevision($staff, 'AbCdEf123456', 0, 'x'), 'not_found');
        $this->refused(static fn () => $mod->retryJob($staff, 0), 'not_found');
        $this->refused(static fn () => $mod->collection($staff, 'AbCdEf123456', 11), 'not_found');
        $this->refused(static fn () => $mod->collectionAction($staff, 'AbCdEf123456', 'hide', ''), 'invalid');
        $this->refused(static fn () => $mod->banUser($staff, 'nope', 'x'), 'not_found');
        $this->refused(static fn () => $mod->liftChannelRestriction($staff, 'nope', 'x'), 'not_found');
        $this->refused(static fn () => $mod->flags($staff, 'open', 'short'), 'not_found');
        $this->assertSame([], $this->coreRequests('POST /mod/pastes/AbCdEf123456/hide'));

        $this->core('POST /mod/pastes/AbCdEf123456/hide', Http::response(['status' => 'hidden']));
        $this->assertTrue($mod->pasteAction($staff, 'AbCdEf123456', 'hide', ['reason' => 'spam ring'])->ok());
        $this->assertSame(Moderation::reason('ok'), 'ok');
    }

    public function test_every_moderation_adapter_refuses_a_reason_outside_its_bounds_before_core(): void
    {
        $admin = Actor::user(self::STAFF_ID, 'admin', 'root_admin', '127.0.0.1');
        foreach (['', str_repeat('r', Moderation::REASON_MAX + 1), "bad\x07bell"] as $reason) {
            $this->refused(static fn () => app(CrewsApi::class)->moderate($admin, 'ink', 'hide', $reason), 'invalid');
            $this->refused(static fn () => app(MediaApi::class)->decide($admin, 'AbCdEf123456', 0, 'remove', $reason), 'invalid');
            $this->refused(static fn () => app(DiscoveryApi::class)->veto($admin, $reason), 'invalid');
            $this->refused(static fn () => app(GroupsApi::class)->close($admin, 'AbCdEfGhIjKlMnOpQrStUg', $reason), 'invalid');
            $this->refused(static fn () => app(GroupsApi::class)->suspension($admin, self::STAFF_ID, 'suspend', $reason), 'invalid');
        }
        $this->assertSame([], $this->coreRequests('POST /mod/crews/ink/hide'));
        $this->assertSame([], $this->coreRequests('POST /mod/today/veto'));
        $this->assertSame([], $this->coreRequests('POST /mod/groups/AbCdEfGhIjKlMnOpQrStUg/close'));
        $this->core('POST /mod/today/veto', Http::response(['vetoed' => true]));
        $this->assertTrue(app(DiscoveryApi::class)->veto($admin, str_repeat('r', Moderation::REASON_MAX))->ok());
    }

    public function test_login_locks_are_bounded_and_named_from_a_closed_list(): void
    {
        $throttle = app(Throttle::class);
        $this->refused(static fn () => $throttle->lock('signup', 'alice_01', 60), 'invalid');
        $this->refused(static fn () => $throttle->lock('login', 'alice_01', 0), 'invalid');
        $this->refused(static fn () => $throttle->lock('login', 'alice_01', Throttle::MAX_LOCK_SECONDS + 1), 'invalid');
        $this->refused(static fn () => $throttle->lockedFor('signup', 'alice_01'), 'invalid');
        $throttle->lock('login', 'alice_01', 120);
        $this->assertGreaterThan(110, $throttle->lockedFor('login', 'alice_01'));
        app(Cache::class)->put('doxland-throttle:lock-login:'.hash('sha256', 'bob_02'), PHP_INT_MAX, 60);
        $this->assertSame(Throttle::MAX_LOCK_SECONDS, $throttle->lockedFor('login', 'bob_02'));
        app(Cache::class)->put('doxland-throttle:lock-login:'.hash('sha256', 'carol_03'), 'soon', 60);
        $this->assertSame(0, $throttle->lockedFor('login', 'carol_03'));
    }

    public function test_the_other_adapters_validate_their_ids_and_bounds(): void
    {
        $user = Actor::user(self::STAFF_ID, 'user', 'alice_01', '127.0.0.1');
        $collections = app(CollectionApi::class);
        $this->refused(static fn () => $collections->page($user, 'nope', 1), 'not_found');
        $this->refused(static fn () => $collections->update($user, 'AbCdEf123456', 't', '', 'secret'), 'invalid');
        $this->refused(static fn () => $collections->add($user, 'AbCdEf123456', 'bad id', ''), 'not_found');
        $this->refused(static fn () => $collections->add($user, 'AbCdEf123456', 'AbCdEf123457', str_repeat('n', 201)), 'invalid');
        $this->refused(static fn () => $collections->move($user, 'AbCdEf123456', 'AbCdEf123457', 0), 'invalid');
        $this->refused(static fn () => $collections->move($user, 'AbCdEf123456', 'AbCdEf123457', 501), 'invalid');
        $this->refused(static fn () => $collections->ofUser($user, 'nope', null), 'not_found');
        $this->refused(static fn () => app(AccountApi::class)->revokeApiKey($user, '1 OR 1'), 'not_found');
        $this->refused(static fn () => app(AccountApi::class)->deletePaste($user, '../x'), 'not_found');
        $this->refused(static fn () => app(UserPastes::class)->page($user, 'nope', null), 'not_found');
        $this->refused(static fn () => app(Profiles::class)->response($user, 'nope'), 'not_found');
        $this->assertSame([], $this->coreRequests('POST /collections/AbCdEf123456/items'));
    }
}

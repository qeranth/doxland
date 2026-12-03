<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Actor;
use App\Core\GroupsApi;
use App\Http\Controllers\Account\GroupsController;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class GroupsTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const GID = 'AbCdEfGhIjKlMnOpQrStUg';

    private const OTHER = 'ZyXwVuTsRqPoNmLkJiHgFw';

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function summary(array $overrides = []): array
    {
        return $overrides + ['gid' => self::GID, 'family' => 'group', 'crew_tag' => null, 'role' => 'member', 'state' => 'member', 'members' => 3,
            'epoch' => 2, 'state_version' => 1, 'unread' => false, 'muted' => false, 'rotation_due' => false, 'activity_minute' => '2026-11-08T10:00:00Z'];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function group(array $overrides = []): array
    {
        return self::summary($overrides) + ['log_head' => 4, 'next_seq' => 10, 'devices_version' => 3];
    }

    /** @return array<string, mixed> */
    private static function ref(string $username = 'bob_02'): array
    {
        return ['username' => $username, 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => null];
    }

    /** @return array<string, mixed> */
    private static function member(string $username, string $role = 'member', string $state = 'member'): array
    {
        return ['user' => self::ref($username), 'role' => $role, 'state' => $state, 'joined_day' => '2026-11-01'];
    }

    public function test_group_pages_need_an_account_and_stop_while_messages_are_off(): void
    {
        foreach (['/groups', '/groups/invites', '/groups/new', '/groups/'.self::GID] as $path) {
            $this->get($path)->assertRedirect();
        }
        $this->signedIn();
        config(['doxland.messages' => 'off']);
        $this->get('/groups')->assertStatus(503)->assertHeader('Retry-After', '3600');
        $this->get('/groups/'.self::GID)->assertStatus(503);
        $this->getJson('/j/dm/groups/unread')->assertStatus(503)->assertJsonPath('error.code', 'messages_off');
        $this->get('/messages')->assertStatus(503);
        $this->get('/account/messages')->assertStatus(503);
        $this->assertSame([], $this->coreRequests('GET /groups'));
    }

    public function test_the_list_and_invitations_read_core_strictly(): void
    {
        $this->signedIn();
        $this->core('GET /groups', static fn ($request) => Http::response(str_contains($request->url(), 'state=invited')
            ? ['items' => [self::summary(['gid' => self::OTHER, 'state' => 'invited'])], 'next' => null]
            : ['items' => [self::summary(['unread' => true])], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $page = $this->get('/groups')->assertOk()->assertViewIs('community.groups.index');
        $this->assertSame(self::GID, self::dig($page->viewData('groups'), 0, 'gid'));
        $this->assertSame('2026-11-08T10:00:00Z', self::dig($page->viewData('groups'), 0, 'activity_minute'));
        $this->assertSame(1, $page->viewData('invites'));
        $this->assertSame('http://127.0.0.1/groups/after/AbCdEfGhIjKlMnOpQr', $page->viewData('next'));
        $this->assertStringContainsString('state=member', $this->coreRequests('GET /groups')[0]->url());
        $invites = $this->get('/groups/invites')->assertOk()->assertViewIs('community.groups.invites');
        $this->assertSame('invited', self::dig($invites->viewData('invites'), 0, 'state'));

        foreach ([
            ['items' => [self::summary(['state' => 'invited'])], 'next' => null],
            ['items' => [self::summary(['family' => 'crew', 'crew_tag' => 'ink', 'state_version' => 0])], 'next' => null],
            ['items' => [self::summary(['gid' => 'short'])], 'next' => null],
            ['items' => [self::summary(['members' => 101])], 'next' => null],
            ['items' => [self::summary(['role' => 'admin', 'state' => 'invited'])], 'next' => null],
            ['items' => [self::summary(), self::summary()], 'next' => null],
            ['items' => [self::summary() + ['name' => 'leak']], 'next' => null],
        ] as $broken) {
            $this->core('GET /groups', Http::response($broken));
            $this->get('/groups')->assertStatus(503);
        }
    }

    public function test_group_pages_open_only_for_members_and_are_protected(): void
    {
        $this->signedIn();
        $this->core('GET /groups/'.self::GID, Http::response(self::group()));
        $show = $this->get('/groups/'.self::GID)->assertOk()->assertViewIs('community.groups.show');
        $this->assertSame(['role' => 'member', 'can_manage' => false], $show->viewData('viewer'));
        $this->assertSame(10, self::dig($show->viewData('group'), 'next_seq'));
        $this->get('/groups/'.self::GID.'/settings')->assertForbidden();
        $this->get('/groups/'.self::GID.'/report')->assertOk()->assertViewHas('reasons', GroupsController::REPORT_REASONS);

        $this->core('GET /groups/'.self::OTHER, self::coreError(404, 'not_found'));
        $this->get('/groups/'.self::OTHER)->assertNotFound();
        $this->core('GET /groups/'.self::OTHER, Http::response(self::group(['gid' => self::OTHER, 'state' => 'invited'])));
        $this->get('/groups/'.self::OTHER)->assertNotFound();
        $this->core('GET /groups/'.self::OTHER, Http::response(self::group()));
        $this->get('/groups/'.self::OTHER)->assertStatus(503);
        $this->get('/groups/AbCdEfGhIjKlMnOpQrStUv')->assertNotFound();
        $this->get('/groups/too-short')->assertNotFound();

        $this->core('GET /groups/'.self::GID, Http::response(self::group(['role' => 'admin'])));
        $this->get('/groups/'.self::GID.'/settings')->assertOk()->assertViewHas('viewer', ['role' => 'admin', 'can_manage' => true]);
    }

    public function test_members_page_lists_members_and_offers_friends_to_managers(): void
    {
        $this->signedIn();
        $this->core('GET /groups/'.self::GID, Http::response(self::group(['role' => 'owner'])));
        $this->core('GET /groups/'.self::GID.'/members', Http::response(['items' => [self::member('alice_01', 'owner'), self::member('bob_02'), self::member('dave_04', 'member', 'invited')], 'next' => null]));
        $this->core('GET /friends', Http::response(['items' => [['user' => self::ref('bob_02'), 'since_day' => '2026-11-01'], ['user' => self::ref('carol_03'), 'since_day' => '2026-11-02']], 'next' => null]));
        $page = $this->get('/groups/'.self::GID.'/members')->assertOk()->assertViewIs('community.groups.members');
        $this->assertCount(3, $this->viewArray($page, 'members'));
        $this->assertSame(['carol_03'], self::usernames($page->viewData('friends')));

        $this->core('GET /groups/'.self::GID, Http::response(self::group()));
        $this->get('/groups/'.self::GID.'/members')->assertOk()->assertViewHas('friends', []);
        $this->core('GET /groups/'.self::GID.'/members', Http::response(['items' => [self::member('alice_01', 'owner'), self::member('bob_02', 'owner')], 'next' => null]));
        $this->get('/groups/'.self::GID.'/members')->assertStatus(503);
        $this->core('GET /groups/'.self::GID.'/members', Http::response(['items' => [self::member('bob_02', 'admin', 'invited')], 'next' => null]));
        $this->get('/groups/'.self::GID.'/members')->assertStatus(503);
    }

    public function test_new_group_page_offers_friends_and_says_when_the_account_is_new(): void
    {
        $this->signedIn();
        $this->core('GET /friends', Http::response(['items' => [['user' => self::ref('bob_02'), 'since_day' => '2026-11-01']], 'next' => null]));
        $page = $this->get('/groups/new')->assertOk()->assertViewIs('community.groups.new');
        $this->assertCount(1, $this->viewArray($page, 'friends'));
        $this->assertIsBool($page->viewData('tooNew'));
        $this->core('GET /friends', self::coreError(500, 'boom'));
        $this->get('/groups/new')->assertOk()->assertViewHas('friends', []);
    }

    public function test_mute_and_unmute_are_the_only_web_actions(): void
    {
        $this->signedIn();
        $this->core('POST /groups/'.self::GID.'/mute', Http::response(null, 204));
        $this->post('/groups/'.self::GID.'/mute')->assertRedirect('/groups/'.self::GID)->assertSessionHas('notice.type', 'ok');
        $this->postJson('/groups/'.self::GID.'/mute')->assertOk()->assertExactJson(['muted' => true]);
        $this->core('POST /groups/'.self::GID.'/unmute', self::coreError(409, 'group_closed'));
        $this->post('/groups/'.self::GID.'/unmute')->assertRedirect('/groups/'.self::GID)->assertSessionHas('notice.type', 'error');
        $this->post('/groups/'.self::GID.'/leave')->assertNotFound();
        $this->post('/groups/'.self::GID.'/remove')->assertNotFound();
        $this->core('POST /groups/'.self::OTHER.'/mute', self::coreError(404, 'not_found'));
        $this->post('/groups/'.self::OTHER.'/mute')->assertNotFound();
    }

    public function test_group_reports_are_bounded_before_core(): void
    {
        $this->signedIn();
        $item = ['seq' => 4, 'e' => 2, 'record' => str_repeat('R', 64), 'fk' => str_repeat('F', 43), 'c_f' => str_repeat('C', 43), 'rt' => str_repeat('T', 43), 'minute' => 29_000_000, 'from_device' => 'AbCdEfGhIjKlMnOpQrStUg'];
        foreach ([
            ['reason' => 'mean', 'kind' => 'messages', 'items' => [$item]],
            ['reason' => 'spam', 'items' => [$item]],
            ['reason' => 'spam', 'kind' => 'photos', 'items' => [$item]],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => []],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => array_fill(0, GroupsApi::MAX_REPORT_ITEMS + 1, $item)],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => [$item + ['Bad Key' => 1]]],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => [['record' => 'not armored!']]],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => [['seq' => -1]]],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => [array_fill_keys(range('a', 'm'), 1)]],
            ['reason' => 'spam', 'kind' => 'messages', 'note' => str_repeat('n', GroupsController::NOTE_MAX + 1), 'items' => [$item]],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => [$item], 'extra' => 1],
            ['reason' => 'spam', 'kind' => 'messages', 'items' => [[$item]]],
        ] as $bad) {
            $this->postJson('/groups/'.self::GID.'/report', $bad)->assertStatus(422)->assertJsonPath('error.code', 'invalid');
        }
        $this->assertSame([], $this->coreRequests('POST /groups/'.self::GID.'/report'));
        $this->core('POST /groups/'.self::GID.'/report', Http::response(['id' => 'x'], 201));
        $this->postJson('/groups/'.self::GID.'/report', ['reason' => 'targeting', 'note' => ' look ', 'kind' => 'messages', 'items' => [$item]])->assertStatus(201)->assertExactJson(['ok' => true])->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['reason' => 'targeting', 'note' => 'look', 'kind' => 'messages', 'items' => [$item]], $this->coreBody($this->coreRequests('POST /groups/'.self::GID.'/report')[0]));
        $this->core('POST /groups/'.self::GID.'/report', self::coreError(409, 'duplicate_report'));
        $this->postJson('/groups/'.self::GID.'/report', ['reason' => 'spam', 'kind' => 'messages', 'items' => [$item]])->assertStatus(409)->assertJsonPath('error.code', 'duplicate_report');
    }

    public function test_the_proxy_reaches_group_and_friend_routes_and_nothing_else(): void
    {
        $this->signedIn();
        $device = '0199a2b4-0000-7000-8000-00000000d001';
        $this->core('GET /groups/'.self::GID.'/messages/'.$device, Http::response(['items' => [], 'cursor' => 0, 'last_seq' => 0, 'more' => false]));
        $this->get('/j/dm/groups/'.self::GID.'/messages/'.$device.'/after/41', ['Accept' => 'application/json'])->assertOk();
        $this->assertStringEndsWith('/groups/'.self::GID.'/messages/'.$device.'?after=41', $this->coreRequests('GET /groups/'.self::GID.'/messages/'.$device)[0]->url());
        $this->get('/j/dm/groups/'.self::GID.'/messages/'.$device, ['Accept' => 'application/json'])->assertOk();
        $this->core('GET /groups/'.self::GID.'/state', Http::response(['state' => null, 'state_version' => 1, 'epoch' => 1, 'avatar' => []]));
        $this->get('/j/dm/groups/'.self::GID.'/state', ['Accept' => 'application/json'])->assertOk();
        $this->core('POST /groups/reserve', Http::response(['gid' => self::GID, 'ticket' => str_repeat('T', 43), 'expires' => 1], 201));
        $this->postJson('/j/dm/groups/reserve', [])->assertCreated();
        $this->core('POST /groups/invites/'.self::GID.'/join', Http::response(['gid' => self::GID, 'rotation_due' => true]));
        $this->postJson('/j/dm/groups/invites/'.self::GID.'/join', [])->assertOk();
        $this->core('POST /dm/with/bob_02/wait', Http::response(['sent' => true]));
        $this->postJson('/j/dm/with/bob_02/wait', [])->assertOk();
        $this->core('GET /friends/bob_02/identity', Http::response(['dxid' => str_repeat('D', 60)]));
        $this->get('/j/dm/friends/bob_02/identity', ['Accept' => 'application/json'])->assertOk();
        $this->core('POST /dm/bundles', Http::response(['bundles' => []]));
        $this->postJson('/j/dm/bundles', ['context' => 'group', 'devices' => []])->assertOk();
        $this->core('PUT /groups/'.self::GID.'/cursor', Http::response(null, 204));
        $this->putJson('/j/dm/groups/'.self::GID.'/cursor', ['seq' => 3])->assertOk()->assertExactJson([]);
        $refused = $this->metric('doxland_web_proxy_total', ['proxy' => 'groups', 'status_class' => 'refused']);
        foreach ([['GET', 'groups/'.self::GID.'/report'], ['POST', 'groups/'.self::GID.'/mute'], ['DELETE', 'groups/'.self::GID], ['GET', 'groups/'.self::GID.'/messages/after/01'], ['GET', 'groups/'.self::GID.'/messages'],
            ['GET', 'groups/short/log'], ['POST', 'friends/bob_02/request'], ['GET', 'mod/groups']] as [$method, $path]) {
            $this->call($method, '/j/dm/'.$path, [], [], [], ['CONTENT_TYPE' => 'application/json', 'HTTP_ACCEPT' => 'application/json'], $method === 'GET' || $method === 'DELETE' ? null : '{"a":1}')->assertNotFound();
        }
        $this->assertGreaterThan($refused, $this->metric('doxland_web_proxy_total', ['proxy' => 'groups', 'status_class' => 'refused']));
    }

    public function test_the_unread_group_count_is_kept_per_session_and_bounded(): void
    {
        $this->signedIn();
        $this->core('GET /me/counts', Http::response(['notifications' => 0, 'messages' => 0, 'groups' => 2, 'friend_requests' => 0, 'crew_requests' => 0]));
        $api = app(GroupsApi::class);
        $session = app('session.store');
        $actor = Actor::user(self::user()->id, 'user', 'alice_01', '127.0.0.1');
        $first = $api->recentUnread($session, $actor);
        $this->assertSame($first, $api->recentUnread($session, $actor));
        $this->assertSame(2, $first);
        $this->assertCount(1, $this->coreRequests('GET /me/counts'));
        GroupsApi::forgetUnread($session);
        $this->core('GET /me/counts', Http::response(['notifications' => 0, 'messages' => 0, 'groups' => GroupsApi::MAX_UNREAD + 1, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->assertSame(GroupsApi::MAX_UNREAD, $api->recentUnread($session, $actor));
        GroupsApi::forgetUnread($session);
        $this->core('GET /me/counts', Http::response(['notifications' => 0, 'messages' => 0, 'groups' => -1, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->assertNull($api->recentUnread($session, $actor));
        config(['doxland.messages' => 'off']);
        $this->assertNull($api->recentUnread($session, $actor));
        $this->assertCount(3, $this->coreRequests('GET /me/counts'));
    }
}

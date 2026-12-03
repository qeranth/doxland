<?php

declare(strict_types=1);

namespace Tests\Feature\Round7;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\MessagesApi;
use App\Support\Http\Secrets;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class MessagesTest extends TestCase
{
    use FakesCore;

    private const CONV = '0199a2b4-0000-7000-8000-0000000000c1';

    private const DEVICE = '0199a2b4-0000-7000-8000-0000000000d1';

    private const BOB = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b6c';

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
    }

    /** @return array<string, mixed> */
    private static function ref(string $username = 'bob_02'): array
    {
        return ['username' => $username, 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => null];
    }

    /**
     * @param  array<string, mixed>|null  $conv
     * @return array<string, mixed>
     */
    private static function with(?array $conv = ['conv' => self::CONV, 'state' => 'open', 'muted' => false, 'unread' => false, 'mine' => false], bool $canSend = true): array
    {
        return ['with' => self::ref(), 'user_id' => self::BOB, 'conv' => $conv, 'can_send' => $canSend];
    }

    /** @return array<string, mixed> */
    private static function item(int $seq = 1): array
    {
        return [
            'seq' => $seq, 'record' => str_repeat('R', 64), 'fk' => str_repeat('F', 43), 'c_f' => str_repeat('C', 43), 'rt' => str_repeat('T', 43),
            'from_device' => self::DEVICE, 'to_device' => '0199a2b4-0000-7000-8000-0000000000d2', 'minute' => 29_000_000,
        ];
    }

    public function test_message_pages_and_the_proxy_need_an_account(): void
    {
        $this->get('/messages')->assertRedirect('/login/back/messages');
        $this->get('/messages/bob_02')->assertRedirect('/login/back/messages/bob_02');
        $this->postJson('/j/dm/send', ['x' => 1])->assertRedirect('/login');
        $this->postJson('/j/dm/live-token', ['device' => self::DEVICE])->assertRedirect('/login');
        $this->assertSame([], $this->coreRequests('POST /dm/send'));
    }

    public function test_the_proxy_forwards_only_listed_routes_with_bounded_queries_and_bodies(): void
    {
        $this->signedIn();
        $server = ['CONTENT_TYPE' => 'application/json', 'HTTP_ACCEPT' => 'application/json'];
        foreach ([['GET', 'send'], ['POST', 'conversations'], ['GET', 'reports'], ['POST', 'reports'], ['DELETE', 'roster'], ['GET', 'crews/ab/keys/all'], ['PUT', 'identity'], ['GET', 'conversations//x']] as [$method, $path]) {
            $this->call($method, '/j/dm/'.$path, [], [], [], $server, $method === 'GET' || $method === 'DELETE' ? null : '{"a":1}')->assertNotFound()->assertJsonPath('error.code', 'not_found');
        }
        $this->call('GET', '/j/dm/users/BOB/identity', [], [], [], $server)->assertNotFound();
        $this->call('GET', '/j/dm/'.str_repeat('a', 201), [], [], [], $server)->assertNotFound();

        $this->core('GET /dm/conversations', Http::response(['items' => [], 'next' => null]));
        $this->get('/j/dm/conversations')->assertOk()->assertExactJson(['items' => [], 'next' => null])->assertHeader('Cache-Control', 'no-store, private');
        $this->get('/j/dm/conversations/after/AbCdEfGhIjKlMnOpQr', ['Accept' => 'application/json'])->assertOk();
        $this->assertStringEndsWith('/dm/conversations?after=AbCdEfGhIjKlMnOpQr', $this->coreRequests('GET /dm/conversations')[1]->url());
        $this->get('/j/dm/conversations/after/short', ['Accept' => 'application/json'])->assertNotFound();
        $this->get('/j/dm/conversations?after=AbCdEfGhIjKlMnOpQr')->assertStatus(301);
        $this->call('POST', '/j/dm/send?x=1', [], [], [], $server, '{"x":1}')->assertStatus(400);
        $this->assertCount(2, $this->coreRequests('GET /dm/conversations'));

        $this->call('POST', '/j/dm/send', [], [], [], $server, '{"x":"'.str_repeat('a', MessagesApi::MAX_BODY_BYTES).'"}')->assertStatus(413);
        $this->call('POST', '/j/dm/send', [], [], [], $server, '["list"]')->assertStatus(422);
        $this->call('POST', '/j/dm/send', [], [], [], $server, '{"broken"')->assertStatus(422);
        $this->call('DELETE', '/j/dm/identity', [], [], [], $server, '{"x":1}')->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /dm/send'));

        $this->core('POST /dm/send', Http::response(['seq' => 9], 201));
        $before = $this->metric('doxland_web_proxy_total', ['proxy' => 'dm', 'status_class' => '2xx']);
        $this->postJson('/j/dm/send', ['to' => 'bob_02', 'records' => [1, 2]])->assertStatus(201)->assertExactJson(['seq' => 9]);
        $this->assertSame(['to' => 'bob_02', 'records' => [1, 2]], $this->coreBody($this->coreRequests('POST /dm/send')[0]));
        $this->assertSame($before + 1, $this->metric('doxland_web_proxy_total', ['proxy' => 'dm', 'status_class' => '2xx']));

        $this->core('DELETE /dm/devices/'.self::DEVICE, Http::response(null, 204));
        $this->delete('/j/dm/devices/'.self::DEVICE, [], ['Accept' => 'application/json'])->assertOk()->assertExactJson([]);
        $this->core('POST /crews/ink/grants', self::coreError(403, 'not_member'));
        $refused = $this->metric('doxland_web_proxy_total', ['proxy' => 'crew_keys', 'status_class' => '4xx']);
        $this->postJson('/j/dm/crews/ink/grants', ['g' => 1])->assertForbidden()->assertJsonPath('error.code', 'not_member');
        $this->assertSame($refused + 1, $this->metric('doxland_web_proxy_total', ['proxy' => 'crew_keys', 'status_class' => '4xx']));
    }

    public function test_identity_answers_and_live_tokens_are_never_compressed(): void
    {
        $this->signedIn();
        $this->core('GET /dm/identity', Http::response(['identity' => str_repeat('I', 60)]));
        $this->get('/j/dm/identity')->assertOk()->assertHeader(Secrets::HEADER, 'no');
        $this->core('GET /dm/conversations', Http::response(['items' => [], 'next' => null]));
        $this->assertFalse($this->get('/j/dm/conversations')->headers->has(Secrets::HEADER));

        foreach ([[], ['device' => 'x'], ['device' => self::DEVICE, 'extra' => 1]] as $body) {
            $this->postJson('/j/dm/live-token', $body)->assertStatus(422);
        }
        $this->core('POST /dm/live-token', Http::response(['token' => str_repeat('L', 43), 'expires_at' => '2099-01-01T00:00:00Z']));
        $this->postJson('/j/dm/live-token', ['device' => self::DEVICE])->assertOk()
            ->assertExactJson(['token' => str_repeat('L', 43), 'expires_at' => '2099-01-01T00:00:00Z'])
            ->assertHeader(Secrets::HEADER, 'no')->assertHeader('Cache-Control', 'no-store, private');
        $this->assertSame(['device' => self::DEVICE], $this->coreBody($this->coreRequests('POST /dm/live-token')[0]));
        $this->core('POST /dm/live-token', Http::response(['token' => 'short', 'expires_at' => '2099-01-01T00:00:00Z']));
        $this->postJson('/j/dm/live-token', ['device' => self::DEVICE])->assertStatus(503);
    }

    public function test_crew_log_paging_is_path_based_and_reaches_core_as_a_cursor(): void
    {
        $this->signedIn();
        $this->core('GET /crews/ink/log', Http::response(['entries' => [], 'head' => null, 'more' => false]));
        $this->get('/j/dm/crews/ink/log/after/3')->assertOk()->assertExactJson(['entries' => [], 'head' => null, 'more' => false]);
        $sent = $this->coreRequests('GET /crews/ink/log');
        $this->assertCount(1, $sent);
        $this->assertStringEndsWith('/crews/ink/log?after=3', $sent[0]->url());
        $this->get('/j/dm/crews/ink/log/after/03')->assertNotFound();
        $this->get('/j/dm/crews/ink/log/after/123456')->assertNotFound();
    }

    public function test_the_conversation_list_reads_core_rows_and_names_the_peer(): void
    {
        $this->signedIn();
        $row = ['conv' => self::CONV, 'with' => self::ref(), 'user_id' => self::BOB, 'state' => 'open', 'unread' => true, 'muted' => false, 'mine' => true, 'activity' => '2026-11-08T10:00:00Z'];
        $this->core('GET /dm/conversations', Http::response(['items' => [$row, ['with' => null, 'conv' => self::DEVICE] + $row], 'next' => null]));
        $this->core('GET /me/counts', Http::response(['notifications' => 0, 'messages' => 1, 'groups' => 0, 'friend_requests' => 0, 'crew_requests' => 0]));
        $page = $this->get('/messages')->assertOk();
        $this->assertStringContainsString('data-peer="'.self::BOB.'"', (string) $page->getContent());
        $this->assertSame(1, mb_substr_count((string) $page->getContent(), 'data-dm-row'));
        $this->core('GET /dm/conversations', Http::response(['items' => [['unread' => 3] + $row], 'next' => null]));
        $this->get('/messages')->assertStatus(503);
    }

    public function test_starting_a_conversation_checks_the_name_and_leaves_the_rest_to_the_conversation_page(): void
    {
        $this->signedIn();
        $this->get('/messages/new')->assertOk();
        foreach (['', 'x', 'alice_01', '../admin', str_repeat('a', 25)] as $name) {
            $this->post('/messages/new', ['username' => $name])->assertStatus(422)->assertSee($this->lang('community.messages.cannot'));
        }
        $this->post('/messages/new', ['username' => ' BOB_02 '])->assertStatus(303)->assertRedirect('/messages/bob_02');
        $this->post('/messages/new', ['username' => 'nobody_9'])->assertStatus(303)->assertRedirect('/messages/nobody_9');
        $this->assertSame([], $this->coreRequests('GET /dm/with/bob_02'));
        $this->assertSame([], $this->coreRequests('GET /dm/with/nobody_9'));
    }

    public function test_a_conversation_page_allows_the_crypto_worker_and_blob_images_and_names_its_state(): void
    {
        $this->signedIn();
        $this->core('GET /dm/with/bob_02', Http::response(self::with()));
        $response = $this->get('/messages/bob_02')->assertOk()->assertViewHas('canSend', true)->assertViewHas('withId', self::BOB)->assertViewHas('state', 'ready');
        $policy = (string) $response->headers->get('Content-Security-Policy');
        $this->assertStringContainsString("'wasm-unsafe-eval'", $policy);
        $this->assertStringContainsString("img-src 'self' blob:", $policy);
        $this->core('GET /dm/with/bob_02', Http::response(self::with(null) + ['state' => 'waiting', 'first' => 'request']));
        $this->get('/messages/bob_02')->assertOk()->assertViewHas('state', 'waiting')->assertViewHas('first', 'request')->assertSee('data-first="request"', false);
        $this->core('GET /dm/with/bob_02', Http::response(self::with(null) + ['state' => 'ready', 'first' => 'direct']));
        $this->get('/messages/bob_02')->assertOk()->assertViewHas('first', 'direct')->assertDontSee('data-first=', false);
        $this->core('GET /dm/with/bob_02', Http::response(self::with() + ['state' => 'ready', 'first' => 'request']));
        $this->get('/messages/bob_02')->assertOk()->assertViewHas('first', null)->assertDontSee('data-first=', false);
        foreach ([['state' => 'waiting'], ['state' => 'later', 'first' => null], ['state' => 'ready', 'first' => 'maybe']] as $malformed) {
            $this->core('GET /dm/with/bob_02', Http::response(self::with() + $malformed));
            $this->get('/messages/bob_02')->assertStatus(503);
        }
        $this->core('GET /dm/with/bob_02', Http::response(self::with(['conv' => self::CONV, 'state' => 'request', 'muted' => false, 'unread' => false, 'mine' => true])));
        $this->get('/messages/bob_02')->assertOk()->assertViewHas('state', 'request');
        $this->core('GET /dm/with/bob_02', Http::response(self::with(['conv' => self::CONV, 'state' => 'closed', 'muted' => false, 'unread' => false, 'mine' => true], false)));
        $this->get('/messages/bob_02')->assertOk()->assertViewHas('state', 'closed');
        $this->core('GET /dm/with/bob_02', Http::response(self::with(['conv' => self::CONV, 'state' => 'open', 'muted' => false, 'unread' => false, 'mine' => true], false)));
        $this->get('/messages/bob_02')->assertOk()->assertViewHas('state', 'closed');
        $this->core('GET /dm/with/bob_02', Http::response(['with' => self::ref(), 'user_id' => 'nope', 'conv' => null, 'can_send' => true]));
        $this->get('/messages/bob_02')->assertStatus(503);
        foreach ([self::coreError(404, 'dm_not_allowed'), self::coreError(403, 'dm_not_allowed'), Http::response(['with' => self::ref('nobody_9')] + self::with(null, false))] as $refusal) {
            $this->core('GET /dm/with/nobody_9', $refusal);
            $cannot = $this->get('/messages/nobody_9')->assertOk()->assertViewHas('state', 'cannot')->assertViewHas('username', 'nobody_9')->assertViewHas('with', null);
            $this->assertStringNotContainsString("'wasm-unsafe-eval' 'unsafe", (string) $cannot->headers->get('Content-Security-Policy'));
        }
        $this->get('/messages/alice_01')->assertOk()->assertViewHas('state', 'cannot');
        $this->assertSame([], $this->coreRequests('GET /dm/with/alice_01'));
        $this->get('/messages/NOT-A-NAME')->assertNotFound();
    }

    public function test_conversation_actions_map_to_core_and_dangerous_ones_need_confirmation(): void
    {
        $this->signedIn();
        $this->core('GET /dm/with/bob_02', Http::response(self::with(['conv' => self::CONV, 'state' => 'request', 'muted' => false, 'unread' => true, 'mine' => false])));
        $this->core('POST /dm/conversations/'.self::CONV.'/accept', Http::response(['state' => 'open']));
        $this->post('/messages/bob_02/accept')->assertStatus(303)->assertRedirect('/messages/bob_02');
        $this->postJson('/messages/bob_02/accept')->assertOk()->assertExactJson(['state' => 'open']);
        $this->post('/messages/bob_02/decline')->assertStatus(303)->assertRedirect('/messages/bob_02');
        $this->assertSame([], $this->coreRequests('POST /dm/conversations/'.self::CONV.'/decline'));
        $this->core('POST /dm/conversations/'.self::CONV.'/hide', Http::response(['state' => 'closed']));
        $this->post('/messages/bob_02/delete', ['confirm' => '1'])->assertStatus(303)->assertRedirect('/messages');
        $this->assertCount(1, $this->coreRequests('POST /dm/conversations/'.self::CONV.'/hide'));
        $this->post('/messages/bob_02/explode')->assertNotFound();

        $this->core('GET /dm/with/bob_02', Http::response(self::with(['conv' => self::CONV, 'state' => 'request', 'muted' => false, 'unread' => false, 'mine' => true])));
        $this->postJson('/messages/bob_02/accept')->assertStatus(409)->assertJsonPath('error.code', 'dm_not_allowed');
        $this->core('GET /dm/with/bob_02', Http::response(self::with(null)));
        $this->post('/messages/bob_02/mute')->assertStatus(303);
        $this->assertSame([], $this->coreRequests('POST /dm/conversations/'.self::CONV.'/mute'));
    }

    public function test_message_reports_carry_only_validated_records_to_core(): void
    {
        $this->signedIn();
        $this->core('GET /dm/with/bob_02', Http::response(self::with()));
        $this->get('/messages/bob_02/report')->assertOk()->assertViewHas('reasons', ['harassment', 'spam', 'illegal', 'other']);
        $good = ['reason' => 'harassment', 'note' => 'threats', 'items' => [self::item(1), self::item(2)]];
        $bad = [
            ['reason' => 'boring'] + $good,
            ['items' => []] + $good,
            ['items' => array_map(self::item(...), range(1, 11))] + $good,
            ['items' => [self::item(1), self::item(1)]] + $good,
            ['items' => [array_diff_key(self::item(), ['minute' => true])]] + $good,
            ['items' => [array_merge(self::item(), ['seq' => 0])]] + $good,
            ['items' => [array_merge(self::item(), ['fk' => 'short'])]] + $good,
            ['items' => [array_merge(self::item(), ['extra' => 1])]] + $good,
            $good + ['conv' => self::CONV],
            ['note' => str_repeat('n', 501)] + $good,
        ];
        foreach ($bad as $body) {
            $this->postJson('/messages/bob_02/report', $body)->assertStatus(422);
        }
        $this->assertSame([], $this->coreRequests('POST /dm/reports'));
        $this->core('POST /dm/reports', Http::response(['report' => ['id' => '0199a2b4-0000-7000-8000-000000000001']], 201));
        $this->postJson('/messages/bob_02/report', $good)->assertStatus(201)->assertExactJson(['ok' => true]);
        $this->assertSame(['conv' => self::CONV] + $good, $this->coreBody($this->coreRequests('POST /dm/reports')[0]));
        $this->core('GET /dm/with/bob_02', Http::response(self::with(null)));
        $this->postJson('/messages/bob_02/report', $good)->assertNotFound();
    }

    public function test_message_settings_save_one_of_three_choices_and_remove_devices(): void
    {
        $this->signedIn();
        $this->core('GET /dm/settings', Http::response(['who' => 'following']));
        $this->get('/account/messages')->assertOk();
        $this->post('/account/messages', ['who' => 'strangers'])->assertStatus(303)->assertSessionHasErrors('who');
        $this->assertSame([], $this->coreRequests('PUT /dm/settings'));
        $this->core('PUT /dm/settings', Http::response(['who' => 'nobody']));
        $this->post('/account/messages', ['who' => 'nobody'])->assertStatus(303)->assertRedirect('/account/messages')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['who' => 'nobody'], $this->coreBody($this->coreRequests('PUT /dm/settings')[0]));
        $this->core('DELETE /dm/devices/'.self::DEVICE, Http::response(null, 204));
        $this->post('/account/messages/devices/'.self::DEVICE.'/remove', ['confirm' => '1'])->assertStatus(303)->assertRedirect('/account/messages');
        $this->assertCount(1, $this->coreRequests('DELETE /dm/devices/'.self::DEVICE));
        $this->post('/account/messages/devices/nope/remove', ['confirm' => '1'])->assertNotFound();
    }

    public function test_message_settings_list_the_devices_of_the_identity_core_answers(): void
    {
        $this->signedIn();
        $this->core('GET /dm/settings', Http::response(['who' => 'following']));
        $identity = [
            'aik_version' => 1, 'roster_version' => 2, 'dxid' => str_repeat('A', 204), 'aki1' => str_repeat('B', 135), 'roster' => str_repeat('C', 120),
            'devices' => [['device' => self::DEVICE, 'added_day' => '2026-11-08', 'last_fetch_day' => '2026-11-09', 'one_time_keys' => 50, 'fallback_day' => '2026-11-08']],
            'previous' => null,
        ];
        $this->core('GET /dm/identity', Http::response(['identity' => $identity]));
        $this->get('/account/messages')->assertOk()->assertSee('data-device="'.self::DEVICE.'"', false);
        $this->core('GET /dm/identity', Http::response(['identity' => array_diff_key($identity, ['previous' => true])]));
        $this->get('/account/messages')->assertStatus(503);
    }
}

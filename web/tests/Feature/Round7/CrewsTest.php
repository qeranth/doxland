<?php

declare(strict_types=1);

namespace Tests\Feature\Round7;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Auth\Middleware\RequireRecentPassword;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class CrewsTest extends TestCase
{
    use FakesCore;

    private const CREW = '0199a2b4-0000-7000-8000-0000000000e1';

    private function signedIn(): void
    {
        $this->withoutMiddleware([EnsureSessionIsValid::class, RequireRecentPassword::class]);
        $this->actingAs(self::user());
    }

    /**
     * @param  array<string, mixed>  $crew
     * @param  array<string, mixed>  $viewer
     * @return array<string, mixed>
     */
    private static function loaded(array $crew = [], array $viewer = []): array
    {
        return [
            'crew' => $crew + ['crew_id' => self::CREW, 'tag' => 'ink', 'name' => 'Ink Club', 'description' => 'we write', 'members' => 3, 'created_at' => '2026-10-01T09:00:00Z', 'join_policy' => 'anyone', 'state' => 'active', 'text_state' => 'clear'],
            'viewer' => $viewer + ['role' => null, 'invited' => false, 'requested' => false, 'can_ask' => true, 'has_key' => false, 'has_grant' => false]
                + (($viewer['role'] ?? null) === null ? ['key_epoch' => null, 'rotation_due' => null] : ['key_epoch' => 1, 'rotation_due' => false]),
        ];
    }

    public function test_crew_pages_read_strictly_and_refuse_unknown_tags(): void
    {
        $this->core('GET /crews/ink', Http::response(self::loaded()));
        $this->core('GET /crews/ink/pastes', Http::response(['items' => [], 'next' => null]));
        $response = $this->get('/crew/ink')->assertOk();
        $this->assertSame([], $response->headers->getCookies());
        $this->core('GET /crews/ink', Http::response(['crew' => self::loaded()['crew'], 'viewer' => null]));
        $this->get('/crew/ink')->assertOk()->assertDontSee('/crew/ink/ask', false);
        $this->get('/crew/INK')->assertNotFound();
        $this->get('/crew/i')->assertNotFound();
        $this->core('GET /crews/zz', self::coreError(404, 'not_found'));
        $this->get('/crew/zz')->assertNotFound();
        $this->core('GET /crews/ink', Http::response(self::loaded(['tag' => 'pen'])));
        $this->get('/crew/ink')->assertStatus(503);
        $this->core('GET /crews/ink', Http::response(self::loaded([], ['role' => 'member', 'can_ask' => true])));
        $this->get('/crew/ink')->assertStatus(503);
        $this->core('GET /crews/ink', Http::response(self::loaded(['name' => null, 'description' => 'orphan'])));
        $this->get('/crew/ink')->assertStatus(503);
    }

    public function test_creating_a_crew_validates_tag_name_text_and_policy_before_core(): void
    {
        $this->post('/crews/new', ['tag' => 'ink', 'name' => 'Ink Club'])->assertRedirect('/login');
        $this->signedIn();
        $this->get('/crews/new')->assertOk();
        foreach ([
            ['tag' => 'x', 'name' => 'Ink Club'],
            ['tag' => '1nk', 'name' => 'Ink Club'],
            ['tag' => 'toolong', 'name' => 'Ink Club'],
            ['tag' => 'ink', 'name' => 'ab'],
            ['tag' => 'ink', 'name' => "Ink\u{202E}Club"],
            ['tag' => 'ink', 'name' => 'Ink Club', 'join_policy' => 'secret'],
            ['tag' => 'ink', 'name' => 'Ink Club', 'description' => str_repeat('d', 501)],
        ] as $fields) {
            $this->post('/crews/new', $fields)->assertStatus(303)->assertRedirect('/crews/new')->assertSessionHasErrors();
        }
        $this->post('/crews/new', ['tag' => 'ink', 'name' => 'ab'])->assertSessionHasErrors(['name' => $this->lang('validation.codes.crew_name_invalid')]);
        $this->assertSame([], $this->coreRequests('POST /crews'));

        $this->core('POST /crews', self::coreError(409, 'tag_taken'));
        $this->post('/crews/new', ['tag' => ' INK ', 'name' => ' Ink Club '])->assertRedirect('/crews/new')->assertSessionHasErrors('tag');
        $sent = $this->coreBody($this->coreRequests('POST /crews')[0]);
        $crewId = $sent['crew_id'] ?? null;
        $this->assertIsString($crewId);
        $this->assertMatchesRegularExpression('/\A[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\z/', $crewId);
        unset($sent['crew_id']);
        $this->assertSame(['tag' => 'ink', 'name' => 'Ink Club', 'description' => '', 'join_policy' => 'anyone'], $sent);
        $this->core('POST /crews', Http::response(['crew' => ['tag' => 'ink']], 201));
        $this->post('/crews/new', ['tag' => 'ink', 'name' => 'Ink Club', 'join_policy' => 'invite'])->assertStatus(303)->assertRedirect('/crew/ink');
    }

    public function test_member_actions_reach_their_core_routes_and_dangerous_ones_ask_first(): void
    {
        $this->signedIn();
        foreach (['join' => 'invites/accept', 'ask' => 'requests', 'decline' => 'invites/decline'] as $route => $core) {
            $this->core('POST /crews/ink/'.$core, Http::response(['ok' => true]));
            $this->post('/crew/ink/'.$route)->assertStatus(303)->assertSessionHas('notice.type', 'ok');
            $this->assertCount(1, $this->coreRequests('POST /crews/ink/'.$core));
        }
        $this->post('/crew/ink/leave')->assertStatus(303)->assertRedirect('/crew/ink');
        $this->assertSame([], $this->coreRequests('POST /crews/ink/leave'));
        $this->core('POST /crews/ink/leave', Http::response(['ok' => true]));
        $this->post('/crew/ink/leave', ['confirm' => '1'])->assertRedirect('/account/crew');
        $this->postJson('/crew/ink/leave')->assertOk()->assertExactJson(['ok' => true]);

        $this->core('POST /crews/ink/invites/accept', self::coreError(409, 'crew_full'));
        $this->postJson('/crew/ink/join')->assertStatus(409)->assertJsonPath('error.code', 'crew_full');
        $this->post('/crew/BAD/join')->assertNotFound();
    }

    public function test_invites_requests_roles_and_ownership_are_validated(): void
    {
        $this->signedIn();
        $this->post('/crew/ink/invite', ['username' => 'NO SUCH'])->assertStatus(303)->assertSessionHasErrors('username');
        $this->postJson('/crew/ink/invite', ['username' => 'bob_02', 'grant' => str_repeat('G', 32)])->assertStatus(422);
        $this->postJson('/crew/ink/invite', ['username' => 'bob_02', 'entry' => 'short'])->assertStatus(422);
        $this->postJson('/crew/ink/invite', ['username' => 'bob_02', 'role' => 'owner'])->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /crews/ink/invites'));
        $this->core('POST /crews/ink/invites', Http::response(['ok' => true]));
        $this->postJson('/crew/ink/invite', ['username' => 'bob_02', 'entry' => str_repeat('E', 32), 'grant' => str_repeat('G', 32)])->assertOk();
        $this->assertSame(['username' => 'bob_02', 'entry' => str_repeat('E', 32), 'grant' => str_repeat('G', 32)], $this->coreBody($this->coreRequests('POST /crews/ink/invites')[0]));

        $this->postJson('/crew/ink/requests/bob_02/accept', ['username' => 'carol_03', 'entry' => str_repeat('E', 32)])->assertStatus(422);
        $this->core('POST /crews/ink/requests/bob_02/accept', Http::response(['ok' => true]));
        $this->postJson('/crew/ink/requests/bob_02/accept', ['entry' => str_repeat('E', 32)])->assertOk();
        $this->assertSame(['entry' => str_repeat('E', 32), 'grant' => null], $this->coreBody($this->coreRequests('POST /crews/ink/requests/bob_02/accept')[0]));

        $this->post('/crew/ink/members/bob_02/role', ['role' => 'owner', 'confirm' => '1'])->assertSessionHasErrors('role');
        $this->post('/crew/ink/members/bob_02/role', ['role' => 'admin'])->assertSessionHasErrors('role');
        $this->core('POST /crews/ink/members/bob_02/role', Http::response(['ok' => true]));
        $this->post('/crew/ink/members/bob_02/role', ['role' => 'admin', 'confirm' => '1'])->assertRedirect('/crew/ink/members');
        $this->assertSame(['role' => 'admin'], $this->coreBody($this->coreRequests('POST /crews/ink/members/bob_02/role')[0]));

        $this->post('/crew/ink/members/bob_02/remove')->assertRedirect('/crew/ink/members');
        $this->assertSame([], $this->coreRequests('POST /crews/ink/members/bob_02/remove'));
        $this->post('/crew/ink/transfer', ['username' => 'bob_02'])->assertSessionHasErrors('username');
        $this->core('POST /crews/ink/transfer', Http::response(['ok' => true]));
        $this->post('/crew/ink/transfer', ['username' => 'bob_02', 'confirm' => '1'])->assertRedirect('/crew/ink/settings');
        $this->post('/crew/ink/delete')->assertRedirect('/crew/ink/settings');
        $this->assertSame([], $this->coreRequests('DELETE /crews/ink'));
        $this->core('DELETE /crews/ink', Http::response(null, 204));
        $this->post('/crew/ink/delete', ['confirm' => '1'])->assertRedirect('/account/crew');
    }

    public function test_crew_reports_take_crew_reasons_and_guests_get_a_notice_cookie(): void
    {
        $this->core('GET /crews/ink', Http::response(self::loaded()));
        $this->get('/crew/ink/report')->assertOk();
        $this->post('/crew/ink/report', ['reason' => 'malware'])->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /reports'));
        $this->core('POST /reports', Http::response(['report' => ['id' => '0199a2b4-0000-7000-8000-000000000001', 'status' => 'open']], 201));
        $this->post('/crew/ink/report', ['reason' => 'impersonation', 'details' => 'pretends to be staff'])
            ->assertStatus(303)->assertRedirect('/crew/ink')->assertCookie('doxland_notice', 'crew_report_filed');
        $body = $this->coreBody($this->coreRequests('POST /reports')[0]);
        $this->assertSame(self::CREW, $body['crew_id']);
        $this->assertSame('impersonation', $body['reason']);
    }

    public function test_the_account_crew_switch_saves_a_boolean(): void
    {
        $this->signedIn();
        $this->post('/account/crew', ['invites' => 'maybe'])->assertSessionHasErrors('invites');
        $this->assertSame([], $this->coreRequests('PUT /account/crew'));
        $this->core('PUT /account/crew', Http::response(['invites' => false]));
        $this->post('/account/crew', ['invites' => '0'])->assertRedirect('/account/crew');
        $this->assertSame(['invites' => false], $this->coreBody($this->coreRequests('PUT /account/crew')[0]));
    }
}

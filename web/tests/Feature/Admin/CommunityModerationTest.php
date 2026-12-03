<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class CommunityModerationTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const WEEK = '2026-w46';

    private const VOTE = '0199a2b4-0000-7000-8000-0000000000d1';

    public function test_a_contest_theme_needs_a_known_theme_and_a_reason_and_is_audited(): void
    {
        $this->signIn($this->staff());
        $this->post('/admin/contests/'.self::WEEK.'/theme', ['theme' => 'lighthouse'])->assertRedirect('/admin/contests')->assertSessionHasErrors('action');
        $this->post('/admin/contests/'.self::WEEK.'/theme', ['theme' => 'volcano', 'reason' => 'better'])->assertSessionHasErrors('action');
        $this->post('/admin/contests/2026-w99/theme', ['theme' => 'lighthouse', 'reason' => 'better'])->assertNotFound();
        $this->assertSame([], $this->serviceRequests('core', 'POST /mod/contests/'.self::WEEK.'/theme'));

        $this->coreService('POST /mod/contests/'.self::WEEK.'/theme', Http::response(['week' => self::WEEK, 'theme' => 'lighthouse']));
        $this->post('/admin/contests/'.self::WEEK.'/theme', ['theme' => 'lighthouse', 'reason' => 'seasonal'])
            ->assertRedirect('/admin/contests')->assertSessionHas('notice.type', 'ok');
        [$request] = $this->serviceRequests('core', 'POST /mod/contests/'.self::WEEK.'/theme');
        $this->assertSame(['theme' => 'lighthouse', 'reason' => 'seasonal'], $request->data());
        $this->assertSame(['admin.contest.theme'], $this->auditActions());
        $this->assertEquals(['theme' => 'lighthouse', 'reason' => 'seasonal'], $this->auditDetails());
    }

    public function test_held_votes_are_released_or_voided_only_with_a_valid_choice(): void
    {
        $this->signIn($this->staff());
        $base = '/admin/contests/'.self::WEEK.'/votes/release';
        $this->post($base, ['votes' => [self::VOTE], 'reason' => 'ok'])->assertRedirect('/admin/contests/'.self::WEEK)->assertSessionHasErrors('action');
        $this->post($base, ['votes' => ['nope'], 'reason' => 'ok', 'confirm' => '1'])->assertSessionHasErrors('action');
        $this->post($base, ['votes' => [], 'reason' => 'ok', 'confirm' => '1'])->assertSessionHasErrors('action');
        $this->post($base, ['votes' => array_fill(0, 101, self::VOTE), 'reason' => 'ok', 'confirm' => '1'])->assertSessionHasErrors('action');
        $this->assertSame([], $this->serviceRequests('core', 'POST /mod/contests/'.self::WEEK.'/votes'));

        $this->coreService('POST /mod/contests/'.self::WEEK.'/votes', Http::response(['changed' => 1]));
        $this->post('/admin/contests/'.self::WEEK.'/votes/void', ['votes' => [self::VOTE, self::VOTE], 'reason' => 'ring', 'confirm' => '1'])
            ->assertRedirect('/admin/contests/'.self::WEEK)->assertSessionHas('notice.type', 'ok');
        [$request] = $this->serviceRequests('core', 'POST /mod/contests/'.self::WEEK.'/votes');
        $this->assertSame(['ids' => [self::VOTE], 'action' => 'void', 'reason' => 'ring'], $request->data());
        $this->assertSame(['admin.contest.votes.void'], $this->auditActions());
        $this->assertEquals(['count' => 1, 'reason' => 'ring'], $this->auditDetails());
    }

    public function test_an_entry_is_disqualified_with_a_confirmed_reason(): void
    {
        $this->signIn($this->staff());
        $path = '/admin/contests/'.self::WEEK.'/entries/Ab3dE5gH9jK1/disqualify';
        $this->post($path, ['reason' => 'off theme'])->assertSessionHasErrors('action');
        $this->coreService('POST /mod/contests/'.self::WEEK.'/entries/Ab3dE5gH9jK1/disqualify', Http::response(['disqualified' => true]));
        $this->post($path, ['reason' => 'off theme', 'confirm' => '1'])->assertRedirect('/admin/contests/'.self::WEEK)->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['admin.contest.disqualify'], $this->auditActions());
        $this->assertEquals(['paste_id' => 'Ab3dE5gH9jK1', 'reason' => 'off theme'], $this->auditDetails());
    }

    public function test_badges_are_revoked_only_by_admins_with_a_known_code(): void
    {
        $member = $this->makeUser('bob_02');
        $this->signIn($this->staff());
        $this->post('/admin/users/bob_02/badges/first_paste/revoke', ['reason' => 'x', 'confirm' => '1'])->assertNotFound();

        $this->signIn($this->staff('admin', 'root_admin'));
        $this->post('/admin/users/bob_02/badges/no_such_badge/revoke', ['reason' => 'mistake', 'confirm' => '1'])
            ->assertRedirect('/admin/users/bob_02')->assertSessionHasErrors('action');
        $this->assertSame([], $this->serviceRequests('core', 'POST /mod/users/'.$member->id.'/badges/no_such_badge/revoke'));

        $this->coreService('POST /mod/users/'.$member->id.'/badges/first_paste/revoke', Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->post('/admin/users/bob_02/badges/first_paste/revoke', ['reason' => 'mistake', 'confirm' => '1'])->assertSessionHasErrors('action');

        $this->coreService('POST /mod/users/'.$member->id.'/badges/first_paste/revoke', Http::response(['revoked' => true]));
        $this->post('/admin/users/bob_02/badges/first_paste/revoke', ['reason' => 'mistake', 'confirm' => '1'])
            ->assertRedirect('/admin/users/bob_02')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['admin.badge.revoke'], $this->auditActions());
        $this->assertEquals(['username' => 'bob_02', 'badge' => 'first_paste', 'reason' => 'mistake'], $this->auditDetails());
    }
}

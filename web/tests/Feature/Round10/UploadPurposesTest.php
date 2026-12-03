<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Http\Controllers\Account\UploadController;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class UploadPurposesTest extends TestCase
{
    use FakesCore;

    private const ATT = '0123456789abcdef0123456789abcdef';

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $this->core('POST /uploads', Http::response(['id' => '0199a2b4-0000-7000-8000-0000000000b1', 'token' => str_repeat('T', 43), 'chunk' => 262_144, 'expires_at' => '2099-01-01T00:00:00Z'], 201));
    }

    /** @return array<string, mixed> */
    private static function e2e(string $purpose, int $variant): array
    {
        return ['purpose' => $purpose, 'mode' => 'e2e', 'declared_bytes' => 4096, 'att_id' => self::ATT, 'variant' => $variant];
    }

    public function test_every_purpose_and_variant_pair_is_forwarded_once_and_refused_pairs_never_reach_core(): void
    {
        $this->signedIn();
        config(['doxland.public_photos' => 'on']);
        $accepted = [];
        foreach (['paste_photo', 'message_photo', 'group_photo', 'group_avatar'] as $purpose) {
            foreach ([0, 1, 2, 3, 4, 5] as $variant) {
                $body = self::e2e($purpose, $variant);
                $allowed = in_array($variant, $purpose === 'group_avatar' ? UploadController::AVATAR_VARIANTS : UploadController::PHOTO_VARIANTS, true);
                $response = $this->postJson('/uploads', $body);
                if ($allowed) {
                    $response->assertStatus(201)->assertHeader('Cache-Control', 'no-store, private');
                    $accepted[] = $body;
                } else {
                    $response->assertStatus(422)->assertJsonPath('error.code', 'invalid');
                }
            }
        }
        $sent = array_map(fn ($request): array => $this->coreBody($request), $this->coreRequests('POST /uploads'));
        $this->assertSame($accepted, $sent);
        $this->assertCount(4 + 4 + 4 + 2, $sent);
    }

    public function test_public_mode_stays_limited_to_paste_photos_for_every_other_purpose(): void
    {
        $this->signedIn();
        config(['doxland.public_photos' => 'on']);
        foreach (['message_photo', 'group_photo', 'group_avatar', 'avatar', 'paste'] as $purpose) {
            $this->postJson('/uploads', ['purpose' => $purpose, 'mode' => 'public', 'declared_bytes' => 10, 'orientation' => 1])
                ->assertStatus(422)->assertJsonPath('error.code', 'invalid');
        }
        $this->postJson('/uploads', ['purpose' => 'paste_photo', 'mode' => 'public', 'declared_bytes' => 10, 'orientation' => 1])->assertStatus(201);
        $this->assertCount(1, $this->coreRequests('POST /uploads'));
    }

    public function test_message_and_group_purposes_wait_for_the_messages_switch(): void
    {
        $this->signedIn();
        config(['doxland.messages' => 'off']);
        $before = $this->metric('doxland_web_photos_total', ['action' => 'start', 'result' => 'messages_off']);
        foreach (['message_photo', 'group_photo', 'group_avatar'] as $purpose) {
            $this->postJson('/uploads', self::e2e($purpose, 3))->assertStatus(503)->assertHeader('Retry-After', '3600')
                ->assertJsonPath('error.code', 'messages_off');
        }
        $this->assertSame($before + 3, $this->metric('doxland_web_photos_total', ['action' => 'start', 'result' => 'messages_off']));
        $this->assertSame([], $this->coreRequests('POST /uploads'));
        $this->postJson('/uploads', self::e2e('paste_photo', 3))->assertStatus(201);
    }

    public function test_guests_cannot_start_any_purpose(): void
    {
        foreach (['message_photo', 'group_photo', 'group_avatar'] as $purpose) {
            $this->postJson('/uploads', self::e2e($purpose, 3))->assertRedirect('/login');
        }
        $this->assertSame([], $this->coreRequests('POST /uploads'));
    }
}

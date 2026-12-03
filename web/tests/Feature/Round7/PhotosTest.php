<?php

declare(strict_types=1);

namespace Tests\Feature\Round7;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Http\Controllers\Account\UploadController;
use App\Support\Http\Secrets;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class PhotosTest extends TestCase
{
    use FakesCore;

    private const ID = 'Ab3dE5gH9jK1';

    private const ATT = '0123456789abcdef0123456789abcdef';

    private const UPLOAD = '0199a2b4-0000-7000-8000-0000000000b1';

    private const JPEG = "\xFF\xD8\xFF\xE0jpeg-bytes";

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
    }

    /** @return array<string, mixed> */
    private static function started(): array
    {
        return ['id' => self::UPLOAD, 'token' => str_repeat('T', 43), 'chunk' => 262_144, 'expires_at' => '2099-01-01T00:00:00Z'];
    }

    /**
     * @param  array<string, string>  $overrides
     * @return array<string, string>
     */
    private function form(array $overrides = []): array
    {
        return array_merge([
            'form_token' => $this->formToken(),
            'title' => 'hello',
            'content' => "print(1)\n",
            'syntax' => 'python',
            'expiry' => '1d',
            'visibility' => 'public',
            'comments_enabled' => '1',
            'encrypted' => '0',
        ], $overrides);
    }

    /**
     * @param  TestResponse<Response>  $response
     * @return list<string>|null
     */
    private function fieldCodes(TestResponse $response, string $field): ?array
    {
        $errors = $response->viewData('fieldErrors');
        $this->assertIsArray($errors);
        $codes = $errors[$field] ?? null;

        return is_array($codes) ? array_values(array_filter($codes, is_string(...))) : null;
    }

    public function test_starting_an_upload_validates_every_field_before_core_and_hides_the_token_from_compression(): void
    {
        $this->signedIn();
        config(['doxland.public_photos' => 'on']);
        $e2e = ['purpose' => 'paste_photo', 'mode' => 'e2e', 'declared_bytes' => 1000, 'att_id' => self::ATT, 'variant' => 3];
        $public = ['purpose' => 'paste_photo', 'mode' => 'public', 'declared_bytes' => 1000, 'orientation' => 1];
        $bad = [
            $e2e + ['extra' => 1],
            ['purpose' => 'avatar'] + $e2e,
            ['mode' => 'plain'] + $e2e,
            ['declared_bytes' => 0] + $e2e,
            ['declared_bytes' => UploadController::MAX_DECLARED + 1] + $e2e,
            ['declared_bytes' => '1000'] + $e2e,
            ['att_id' => 'ABC'] + $e2e,
            ['variant' => 5] + $e2e,
            $e2e + ['orientation' => 1],
            ['declared_bytes' => UploadController::MAX_PUBLIC + 1] + $public,
            ['orientation' => 9] + $public,
            ['purpose' => 'message_photo'] + $public,
            $public + ['att_id' => self::ATT],
        ];
        foreach ($bad as $body) {
            $this->postJson('/uploads', $body)->assertStatus(422)->assertJsonPath('error.code', 'invalid');
        }
        $this->call('POST', '/uploads', [], [], [], ['CONTENT_TYPE' => 'application/json', 'HTTP_ACCEPT' => 'application/json'], '{"purpose":'.str_repeat(' ', 1100).'"x"}')->assertStatus(422);
        $this->call('POST', '/uploads', [], [], [], ['CONTENT_TYPE' => 'application/json', 'HTTP_ACCEPT' => 'application/json'], '[1,2]')->assertStatus(422);
        $this->assertSame([], $this->coreRequests('POST /uploads'));

        $this->core('POST /uploads', Http::response(self::started(), 201));
        $before = $this->metric('doxland_web_photos_total', ['action' => 'start', 'result' => 'started']);
        $response = $this->postJson('/uploads', $e2e)->assertStatus(201)->assertExactJson(self::started())
            ->assertHeader(Secrets::HEADER, 'no')->assertHeader('Cache-Control', 'no-store, private');
        $this->assertFalse($response->headers->has('ETag'));
        $this->assertSame($e2e, $this->coreBody($this->coreRequests('POST /uploads')[0]));
        $this->assertSame($before + 1, $this->metric('doxland_web_photos_total', ['action' => 'start', 'result' => 'started']));
        $this->postJson('/uploads', $public)->assertStatus(201);
        $this->assertSame($public, $this->coreBody($this->coreRequests('POST /uploads')[1]));
    }

    public function test_public_uploads_wait_for_the_switch_and_core_answers_are_checked(): void
    {
        $this->signedIn();
        config(['doxland.public_photos' => 'off']);
        $this->postJson('/uploads', ['purpose' => 'paste_photo', 'mode' => 'public', 'declared_bytes' => 10, 'orientation' => 6])
            ->assertForbidden()->assertJsonPath('error.code', 'public_photos_off');
        $this->assertSame([], $this->coreRequests('POST /uploads'));

        $e2e = ['purpose' => 'message_photo', 'mode' => 'e2e', 'declared_bytes' => 10, 'att_id' => self::ATT, 'variant' => 1];
        $this->core('POST /uploads', self::coreError(429, 'rate_limited', ['retry_after' => 30]));
        $this->postJson('/uploads', $e2e)->assertStatus(429)->assertHeader('Retry-After', '30')->assertJsonPath('error.code', 'rate_limited');
        $this->core('POST /uploads', self::coreError(403, 'photo_quota'));
        $this->postJson('/uploads', $e2e)->assertStatus(403)->assertJsonPath('error.code', 'photo_quota');
        foreach ([['token' => 'short'], ['chunk' => 10], ['expires_at' => '2001-01-01T00:00:00Z'], ['extra' => true]] as $lie) {
            $this->core('POST /uploads', Http::response(array_merge(self::started(), $lie), 201));
            $this->postJson('/uploads', $e2e)->assertStatus(503);
        }
    }

    public function test_guests_cannot_upload_and_discards_pass_core_refusals_through(): void
    {
        $this->postJson('/uploads', ['purpose' => 'paste_photo'])->assertRedirect('/login');
        $this->signedIn();
        $this->core('POST /uploads/'.self::UPLOAD.'/discard', Http::response('{}', 200, ['Content-Type' => 'application/json']));
        $this->postJson('/uploads/'.self::UPLOAD.'/discard')->assertOk()->assertExactJson([]);
        $this->core('POST /uploads/'.self::UPLOAD.'/discard', self::coreError(404, 'not_found'));
        $this->postJson('/uploads/'.self::UPLOAD.'/discard')->assertNotFound()->assertJsonPath('error.code', 'not_found');
        $this->postJson('/uploads/not-a-uuid/discard')->assertNotFound();
        $this->core('POST /uploads/'.self::UPLOAD.'/discard', Http::response('[]', 200, ['Content-Type' => 'application/json']));
        $this->postJson('/uploads/'.self::UPLOAD.'/discard')->assertStatus(503);
    }

    public function test_held_photos_reach_only_signed_in_owners_as_sandboxed_images_without_cookies(): void
    {
        $this->get('/p/'.self::ID.'/photos/0/display')->assertRedirect('/login/back/p/'.self::ID.'/photos/0/display');
        $this->signedIn();
        $this->core('GET /pastes/'.self::ID.'/photos/0/display', Http::response(self::JPEG, 200, ['Content-Type' => 'image/jpeg']));
        $response = $this->get('/p/'.self::ID.'/photos/0/display')->assertOk()
            ->assertHeader('Content-Type', 'image/jpeg')
            ->assertHeader('Content-Security-Policy', "default-src 'none'; sandbox")
            ->assertHeader('Cache-Control', 'no-store, private')
            ->assertHeader('X-Content-Type-Options', 'nosniff');
        $this->assertSame(self::JPEG, $response->getContent());
        $this->assertSame([], $response->headers->getCookies());

        $this->core('GET /pastes/'.self::ID.'/photos/1/thumb', Http::response('<svg onload=alert(1)>', 200, ['Content-Type' => 'image/jpeg']));
        $this->get('/p/'.self::ID.'/photos/1/thumb')->assertStatus(503);
        $this->core('GET /pastes/'.self::ID.'/photos/1/thumb', Http::response(self::JPEG, 200, ['Content-Type' => 'image/svg+xml']));
        $this->get('/p/'.self::ID.'/photos/1/thumb')->assertStatus(503);
        $this->core('GET /pastes/'.self::ID.'/photos/2/full', Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->get('/p/'.self::ID.'/photos/2/full')->assertNotFound();
        $this->core('GET /pastes/'.self::ID.'/photos/2/full', self::coreError(429, 'rate_limited', ['retry_after' => 5]));
        $this->get('/p/'.self::ID.'/photos/2/full')->assertStatus(429);
        foreach (['32/display', '01/display', '0/original', '-1/thumb'] as $bad) {
            $this->get('/p/'.self::ID.'/photos/'.$bad)->assertNotFound();
        }
    }

    public function test_vault_entries_are_validated_and_must_move_the_version_forward(): void
    {
        $this->signedIn();
        $entry = str_repeat('V', 842);
        foreach ([['entry' => 'short', 'version' => 1], ['entry' => $entry, 'version' => -1], ['entry' => $entry, 'version' => '1'], ['entry' => $entry], ['entry' => $entry, 'version' => 1, 'x' => 1]] as $body) {
            $this->putJson('/p/'.self::ID.'/vault-entry', $body)->assertStatus(422);
        }
        $this->assertSame([], $this->coreRequests('PUT /pastes/'.self::ID.'/vault-entry'));

        $this->core('PUT /pastes/'.self::ID.'/vault-entry', Http::response(['version' => 4]));
        $this->putJson('/p/'.self::ID.'/vault-entry', ['entry' => $entry, 'version' => 3])->assertOk()->assertExactJson(['version' => 4]);
        $this->assertSame(['entry' => $entry, 'version' => 4], $this->coreBody($this->coreRequests('PUT /pastes/'.self::ID.'/vault-entry')[0]));
        $this->core('PUT /pastes/'.self::ID.'/vault-entry', Http::response(['version' => 3]));
        $this->putJson('/p/'.self::ID.'/vault-entry', ['entry' => $entry, 'version' => 3])->assertStatus(409)->assertJsonPath('error.code', 'version_conflict');
        $this->core('PUT /pastes/'.self::ID.'/vault-entry', self::coreError(409, 'version_conflict', ['current' => 7]));
        $this->putJson('/p/'.self::ID.'/vault-entry', ['entry' => $entry, 'version' => 3])->assertStatus(409)->assertJsonPath('error.current', 7);
    }

    public function test_paste_photos_need_an_account_matching_modes_and_rank_bounded_counts(): void
    {
        config(['doxland.public_photos' => 'on']);
        $public = static fn (int $count): string => json_encode(array_map(static fn (int $i): array => ['position' => $i, 'upload' => sprintf('0199a2b4-0000-7000-8000-%012d', $i + 1)], range(0, $count - 1)), JSON_THROW_ON_ERROR);
        $guest = $this->post('/new', $this->form(['attachments' => $public(1)]))->assertStatus(422);
        $this->assertSame(['account_required'], $this->fieldCodes($guest, 'attachments'));

        $this->signedIn();
        $tooMany = $this->post('/new', $this->form(['attachments' => $public(9)]))->assertStatus(422);
        $this->assertSame(['slot_count'], $this->fieldCodes($tooMany, 'attachments'));
        foreach (['not json', '{"position":0}', json_encode([['position' => 0, 'upload' => 'x']]), json_encode([['position' => 0, 'upload' => self::UPLOAD], ['position' => 0, 'upload' => '0199a2b4-0000-7000-8000-0000000000b2']])] as $bad) {
            $refused = $this->post('/new', $this->form(['attachments' => (string) $bad]))->assertStatus(422);
            $this->assertSame(['invalid'], $this->fieldCodes($refused, 'attachments'));
        }
        $mixed = $this->post('/new', $this->form(['attachments' => json_encode([['position' => 0, 'att_id' => self::ATT, 'uploads' => [self::UPLOAD]]], JSON_THROW_ON_ERROR)]))->assertStatus(422);
        $this->assertSame(['upload_mode'], $this->fieldCodes($mixed, 'attachments'));
        $stray = $this->post('/new', $this->form(['manifest' => str_repeat('M', 80)]))->assertStatus(422);
        $this->assertSame(['invalid_envelope'], $this->fieldCodes($stray, 'manifest'));
        config(['doxland.public_photos' => 'off']);
        $off = $this->post('/new', $this->form(['attachments' => $public(1)]))->assertStatus(422);
        $this->assertSame(['public_photos_off'], $this->fieldCodes($off, 'attachments'));
        $this->assertSame([], $this->coreRequests('POST /pastes'));

        config(['doxland.public_photos' => 'on']);
        $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'New000000001', 'photo_count' => 2]), 'delete_token' => null], 201));
        $this->post('/new', $this->form(['attachments' => $public(2)]))->assertStatus(303)->assertRedirect('/p/New000000001');
        $body = $this->coreBody($this->coreRequests('POST /pastes')[0]);
        $this->assertSame([['position' => 0, 'upload' => '0199a2b4-0000-7000-8000-000000000001'], ['position' => 1, 'upload' => '0199a2b4-0000-7000-8000-000000000002']], $body['attachments']);
    }

    public function test_protected_photos_fill_a_whole_bucket_and_carry_their_manifest(): void
    {
        $this->signedIn();
        $slots = static fn (int $count): string => json_encode(array_map(static fn (int $i): array => ['position' => $i, 'att_id' => sprintf('%032x', $i + 1), 'uploads' => [sprintf('0199a2b4-0000-7000-8000-%012d', $i + 1)]], range(0, $count - 1)), JSON_THROW_ON_ERROR);
        $fields = ['visibility' => 'unlisted', 'encrypted' => '1', 'title' => '', 'syntax' => 'text', 'display' => 'auto', 'content' => str_repeat('RFhFMgIBAA', 8)];
        $odd = $this->post('/new', $this->form($fields + ['attachments' => $slots(3), 'manifest' => str_repeat('M', 80)]))->assertStatus(422);
        $this->assertSame(['slot_count'], $this->fieldCodes($odd, 'attachments'));
        $missing = $this->post('/new', $this->form($fields + ['attachments' => $slots(4)]))->assertStatus(422);
        $this->assertSame(['required'], $this->fieldCodes($missing, 'manifest'));
        $this->assertSame([], $this->coreRequests('POST /pastes'));

        $this->core('POST /pastes', Http::response(['paste' => self::paste(['id' => 'New000000002', 'visibility' => 'unlisted', 'encrypted' => true, 'syntax' => 'text', 'title' => '', 'display' => 'auto', 'photo_count' => 4]), 'delete_token' => null], 201));
        $this->post('/new', $this->form($fields + ['attachments' => $slots(4), 'manifest' => str_repeat('M', 80)]))->assertStatus(303);
        $body = $this->coreBody($this->coreRequests('POST /pastes')[0]);
        $this->assertIsArray($body['attachments']);
        $this->assertCount(4, $body['attachments']);
        $this->assertSame(str_repeat('M', 80), $body['manifest']);
    }

    public function test_photo_reports_reach_core_with_the_attachment_and_guests_get_a_notice_cookie(): void
    {
        $photo = ['att' => self::ATT, 'position' => 0, 'state' => 'public', 'hold_reason' => null, 'w' => 640, 'h' => 480, 'alt' => 'a cat', 'serve' => str_repeat('S', 22), 'variants' => ['thumb', 'display'],
            'sizes' => [['name' => 'thumb', 'width' => 320, 'height' => 240, 'url' => 'http://127.0.0.1:21080/i/'.str_repeat('S', 22).'/thumb'], ['name' => 'display', 'width' => 640, 'height' => 480, 'url' => 'http://127.0.0.1:21080/i/'.str_repeat('S', 22).'/display']]];
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['photo_count' => 1]), 'viewer' => self::viewer(), 'photos' => ['world' => 'public', 'items' => [$photo]]]));
        $this->get('/p/'.self::ID.'/report/photo/'.self::ATT)->assertOk()->assertViewHas('target', 'photo');
        $this->get('/p/'.self::ID.'/report/photo/'.str_repeat('f', 32))->assertNotFound();
        $this->get('/p/'.self::ID.'/report/photo/NOTHEX')->assertNotFound();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['photo_count' => 1]), 'viewer' => self::viewer()]));
        $this->get('/p/'.self::ID.'/report/photo/'.self::ATT)->assertStatus(503);
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['photo_count' => 1]), 'viewer' => self::viewer(), 'photos' => ['world' => 'public', 'items' => [$photo]]]));
        $this->core('POST /reports', Http::response(['report' => ['id' => '0199a2b4-0000-7000-8000-000000000001', 'status' => 'open']], 201));
        $this->post('/p/'.self::ID.'/report/photo/'.self::ATT, ['reason' => 'personal_data', 'details' => 'x'])
            ->assertStatus(303)->assertRedirect('/p/'.self::ID)->assertCookie('doxland_notice', 'photo_report_filed');
        $body = $this->coreBody($this->coreRequests('POST /reports')[0]);
        $this->assertSame(self::ID, $body['paste_id']);
        $this->assertSame(self::ATT, $body['att_id']);
        $this->assertSame('personal_data', $body['reason']);
        $this->post('/p/'.self::ID.'/report/photo/'.self::ATT, ['reason' => 'nonsense'])->assertStatus(422);
        $this->assertCount(1, $this->coreRequests('POST /reports'));
    }
}

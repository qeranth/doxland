<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Comment;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\PowChallenge;
use App\Core\Data\ViewContent;
use App\Core\Data\Viewer;
use PHPUnit\Framework\TestCase;

final class CoreDataTest extends TestCase
{
    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function meta(array $overrides = []): array
    {
        return array_merge([
            'id' => 'Ab3dE5gH9jK1', 'title' => 'hello', 'owner_id' => null, 'owner_name' => null, 'syntax' => 'text',
            'visibility' => 'public', 'status' => 'active', 'tombstone_reason' => null, 'encrypted' => false,
            'burn_after_read' => false, 'has_password' => false, 'comments_enabled' => true, 'size_bytes' => 5,
            'line_count' => 1, 'views' => 0, 'comment_count' => 0, 'pinned' => false, 'created_at' => '2026-10-31T09:00:00Z',
            'expires_at' => '2026-11-01T09:00:00Z', 'status_changed_at' => null,
        ], $overrides);
    }

    public function test_paste_meta_parses_the_spec_shape(): void
    {
        $paste = PasteMeta::fromArray(self::meta(['blob_hash' => str_repeat('a', 64), 'has_creator_ip' => true]));
        $this->assertSame('Ab3dE5gH9jK1', $paste->id);
        $this->assertTrue($paste->isAnonymous());
        $this->assertSame('2026-11-01 09:00:00', $paste->expiresAt?->format('Y-m-d H:i:s'));
        $this->assertSame(str_repeat('a', 64), $paste->blobHash);
        $this->assertTrue($paste->hasCreatorIp);
    }

    public function test_paste_meta_rejects_anything_off_contract(): void
    {
        $bad = [
            ['id' => '../../etc/pas'],
            ['id' => 'short'],
            ['owner_name' => 'Bad Name'],
            ['owner_id' => 'nope'],
            ['visibility' => 'secret'],
            ['status' => 'gone'],
            ['tombstone_reason' => 'eaten'],
            ['syntax' => 'C++'],
            ['size_bytes' => -1],
            ['views' => '7'],
            ['encrypted' => 1],
            ['created_at' => '2026-10-31 09:00:00'],
            ['title' => str_repeat('x', 121)],
            ['blob_hash' => 'zz'],
        ];
        foreach ($bad as $override) {
            try {
                PasteMeta::fromArray(self::meta($override));
                $this->fail('accepted '.json_encode($override));
            } catch (CoreUnavailable) {
                $this->addToAssertionCount(1);
            }
        }
        $missing = self::meta();
        unset($missing['expires_at']);
        $this->expectException(CoreUnavailable::class);
        PasteMeta::fromArray($missing);
    }

    public function test_plain_previews_validate_segments_and_unknown_classes(): void
    {
        $content = ViewContent::plain(['mode' => 'plain', 'lines' => [[['kw', 'def'], ['zz', ' x']], []], 'truncated' => false], 200);
        $this->assertSame([[['kw', 'def'], ['tx', ' x']], []], $content->lines);
        $this->assertSame('plain', $content->mode);

        foreach ([
            ['mode' => 'html', 'lines' => [], 'truncated' => false],
            ['mode' => 'highlighted', 'lines' => [], 'truncated' => false],
            ['mode' => 'plain', 'lines' => [[['tx', "a\nb"]]], 'truncated' => false],
            ['mode' => 'plain', 'lines' => [[['tx']]], 'truncated' => false],
            ['mode' => 'plain', 'lines' => [[['tx', 1]]], 'truncated' => false],
            ['mode' => 'plain', 'lines' => ['x'], 'truncated' => false],
            ['mode' => 'plain', 'lines' => []],
            ['mode' => 'plain', 'lines' => array_fill(0, 201, []), 'truncated' => true],
            ['mode' => 'encrypted'],
        ] as $data) {
            try {
                ViewContent::plain($data, 200);
                $this->fail('accepted '.json_encode($data));
            } catch (CoreUnavailable) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_plain_text_splitting_follows_the_spec(): void
    {
        $this->assertSame([[['tx', 'a']], [['tx', 'b']]], ViewContent::fromText("a\r\nb\n", 10, 100)->lines);
        $this->assertSame([[['tx', 'a']], [['tx', '']], [['tx', 'b']]], ViewContent::fromText("a\n\nb", 10, 100)->lines);
        $this->assertSame([], ViewContent::fromText('', 10, 100)->lines);
        $this->assertSame([[['tx', "\tş"]]], ViewContent::fromText("\tş", 10, 100)->lines);

        $limited = ViewContent::fromText("1\n2\n3\n4\n", 2, 100);
        $this->assertTrue($limited->truncated);
        $this->assertCount(2, $limited->lines);

        $bytes = ViewContent::fromText(str_repeat("abcdefghi\n", 10), 100, 25);
        $this->assertTrue($bytes->truncated);
        $this->assertCount(2, $bytes->lines);
        $this->assertFalse(ViewContent::fromText("1\n2\n", 2, 100)->truncated);
        $this->assertFalse(ViewContent::fromText(str_repeat('a', 25), 100, 25)->truncated);

        $long = ViewContent::fromText(str_repeat('ş', 20)."\nnext", 100, 25);
        $this->assertTrue($long->truncated);
        $this->assertSame([[['tx', str_repeat('ş', 12)]]], $long->lines);
    }

    public function test_other_dtos(): void
    {
        $viewer = Viewer::fromArray(['is_owner' => true, 'is_staff' => false, 'can_delete' => true, 'can_comment' => false, 'can_report' => false]);
        $this->assertTrue($viewer->canDelete);

        $page = Page::fromArray(['items' => [[
            'id' => '0199a2b4-0000-7000-8000-000000000001', 'paste_id' => 'Ab3dE5gH9jK1', 'author_id' => '0199a2b4-0000-7000-8000-000000000002',
            'author_name' => 'bob', 'body' => '<b>x</b>', 'status' => 'visible', 'created_at' => '2026-10-31T09:00:00Z',
        ]], 'next' => 'AbCdEfGhIjKlMnOp'], Comment::listFrom(...));
        $this->assertSame('<b>x</b>', $page->items[0]->body);
        $this->assertSame('AbCdEfGhIjKlMnOp', $page->next);

        $this->expectException(CoreUnavailable::class);
        Page::fromArray(['items' => [], 'next' => '../../x'], Comment::listFrom(...));
    }

    public function test_pow_challenge_shape(): void
    {
        $challenge = PowChallenge::fromArray(['challenge' => 'v1.paste.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('A', 43), 'bits' => 18, 'expires_at' => '2026-10-31T09:10:00Z']);
        $this->assertSame(18, $challenge->bits);
        $this->expectException(CoreUnavailable::class);
        PowChallenge::fromArray(['challenge' => 'v1.paste.18.x', 'bits' => 18, 'expires_at' => '2026-10-31T09:10:00Z']);
    }

    public function test_core_response_accessors_filter_unexpected_values(): void
    {
        $response = new CoreResponse(422, ['error' => [
            'code' => 'validation_failed',
            'fields' => ['title' => ['too_long', '<x>'], 'Bad Field' => ['invalid'], 'content' => 'nope', 'syntax' => [1]],
            'retry_after' => 30,
            'reason' => 'expired',
            'paste' => ['id' => 'Ab3dE5gH9jK1'],
        ]], 99);
        $this->assertFalse($response->ok());
        $this->assertSame('validation_failed', $response->errorCode());
        $this->assertSame(['title' => ['too_long']], $response->fieldErrors());
        $this->assertSame(30, $response->retryAfter());
        $this->assertSame('expired', $response->errorReason());
        $this->assertSame(['id' => 'Ab3dE5gH9jK1'], $response->errorPaste());

        $odd = new CoreResponse(500, ['error' => ['code' => 'DROP TABLE', 'retry_after' => -5, 'reason' => ['x']]], 12);
        $this->assertNull($odd->errorCode());
        $this->assertSame(12, $odd->retryAfter());
        $this->assertNull($odd->errorReason());
        $this->assertSame([], $odd->fieldErrors());
        $this->assertTrue((new CoreResponse(204, []))->ok());
    }
}

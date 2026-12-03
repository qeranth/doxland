<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Intel\Document;
use App\Core\Data\Json;
use App\Core\Data\ViewContent;
use Illuminate\Support\Facades\Log;

final readonly class PasteDocuments
{
    public const DECODE_LIMIT = 6_291_456;

    public const PAGE_LINES = 10_000;

    public const PAGE_BYTES = 1_048_576;

    public function __construct(private CoreClient $core) {}

    /** @param array<string, mixed> $json */
    public static function parse(array $json, bool $encrypted, string $view, int $maxLines, int $maxBytes): ?ViewContent
    {
        try {
            $content = ViewContent::fromArray(Json::object($json, 'content'), $maxLines, $maxBytes);
        } catch (CoreUnavailable $failure) {
            if ($failure->reason !== 'malformed') {
                throw $failure;
            }
            Log::warning('core document refused', ['kind' => 'document_refused', 'code' => $failure->field]);

            return null;
        }
        if ($encrypted !== ($content->mode === 'encrypted') || (! $encrypted && $content->view !== $view)) {
            Log::warning('core document refused', ['kind' => 'document_refused', 'code' => $encrypted ? 'mode' : 'view']);

            return null;
        }

        return $content;
    }

    public static function fallback(string $text, bool $encrypted, int $maxLines, int $maxBytes): ViewContent
    {
        return $encrypted ? new ViewContent('encrypted', [], false, $text) : ViewContent::fromText($text, $maxLines, $maxBytes);
    }

    /** @param array<string, string> $query */
    public function copyText(Document $document, int $size, bool $ephemeral, string $path, array $query, Actor $actor): ?string
    {
        if ($document->truncated || $document->stats->bytes !== $size) {
            return null;
        }
        $text = $document->text();
        if ($text !== null || $ephemeral) {
            return $text;
        }
        try {
            $response = $this->core->get($path, $query, $actor);
        } catch (CoreUnavailable) {
            return null;
        }
        $raw = $response->ok() ? ($response->json['content'] ?? null) : null;

        return is_string($raw) && mb_strlen($raw, '8bit') === $size ? $raw : null;
    }
}

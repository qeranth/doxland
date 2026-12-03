<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\PhotoReview;

final class AdminPhotos
{
    public const REASONS = ['personal_data', 'id_document', 'report'];

    public static function reason(PhotoReview $photo): string
    {
        return match (true) {
            $photo->holdReason === 'document' => 'id_document',
            $photo->holdReason === 'personal_data' => 'personal_data',
            default => 'report',
        };
    }

    public static function variant(PhotoReview $photo, string $variant): ?string
    {
        return in_array($variant, $photo->variants, true)
            ? route('admin.photos.variant', ['id' => $photo->paste->id, 'position' => $photo->position, 'variant' => $variant])
            : null;
    }

    public static function thumb(PhotoReview $photo): ?string
    {
        return self::variant($photo, 'thumb') ?? self::variant($photo, 'medium') ?? self::variant($photo, 'display');
    }
}

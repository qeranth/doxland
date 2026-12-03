<?php

declare(strict_types=1);

namespace App\Http\ViewData;

use App\Core\Data\Intel\Kind;
use App\Core\Data\PasteMeta;
use App\Core\Data\Viewer;

final class PasteMenu
{
    public const CODE_KINDS = ['code', 'mixed'];

    /**
     * @param  'auto'|'text'|'code'  $view
     * @return array{raw: bool, download: bool, fork: bool, codeView: bool, textView: bool, history: bool, save: bool, collect: bool, about: bool, report: bool, delete: bool, moderate: bool}
     */
    public static function for(PasteMeta $paste, Viewer $viewer, string $view): array
    {
        $active = $paste->status === 'active' && ! $paste->consumed;
        $protected = $paste->isProtected();
        $ephemeral = $paste->isEphemeral();
        $codeShown = $view === 'code';

        return [
            'raw' => $active && ! $protected && ! $paste->encrypted && $paste->purpose === null,
            'download' => $active && ! $ephemeral && ! $paste->hasPassword,
            'fork' => $active && $viewer->canFork && ! $ephemeral,
            'codeView' => $active && ! $codeShown && self::codeFound($paste),
            'textView' => $active && ($codeShown || ($paste->display === 'code' && ! $paste->encrypted)),
            'history' => $viewer->isOwner && $paste->revision >= 2,
            'save' => $active && $viewer->canBookmark,
            'collect' => $active && $viewer->canCollect,
            'about' => true,
            'report' => $viewer->canReport && ! $viewer->isOwner,
            'delete' => $viewer->canDelete && ($viewer->isOwner || $paste->isAnonymous()),
            'moderate' => $viewer->isStaff,
        ];
    }

    private static function codeFound(PasteMeta $paste): bool
    {
        if ($paste->encrypted) {
            return false;
        }

        return match ($paste->display) {
            'auto' => $paste->kind instanceof Kind && in_array($paste->kind->value, self::CODE_KINDS, true),
            'text' => $paste->syntax !== 'text',
            default => false,
        };
    }
}

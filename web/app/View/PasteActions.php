<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\Intel\Document;
use App\Core\Data\PasteMeta;
use App\Core\Data\Viewer;

final readonly class PasteActions
{
    public const CODE_KINDS = ['code', 'mixed'];

    /**
     * @param  list<string>  $row
     * @param  list<string>  $menu
     * @param  list<string>  $last
     * @param  'code'|'text'|null  $toggle
     */
    private function __construct(
        public array $row,
        public array $menu,
        public array $last,
        public ?string $toggle,
    ) {}

    public static function for(PasteMeta $paste, Viewer $viewer, ?Document $document, string $view, bool $graceRead): self
    {
        $protected = $paste->encrypted;
        $owner = $viewer->isOwner;
        if ($graceRead || $paste->consumed) {
            return new self($graceRead ? ['copy'] : [], [], [], null);
        }
        $ephemeral = $paste->isEphemeral();
        $raw = ! $protected && $paste->status === 'active' && $paste->visibility === 'public' && ! $paste->hasPassword && ! $ephemeral;
        $download = ! $ephemeral && ($protected || ! $paste->hasPassword);
        $edit = $owner && $viewer->canEdit;
        $row = $edit ? ['copy', 'share', 'edit'] : ['copy', 'share'];
        if (! $edit && $download) {
            $row[] = 'download';
        }
        $toggle = self::toggle($paste, $document, $view);
        $menu = array_values(array_filter([
            $raw ? 'raw' : null,
            $edit && $download ? 'download' : null,
            $viewer->canFork ? 'fork' : null,
            $viewer->canBookmark && ! $owner ? 'save' : null,
            $viewer->canCollect && ! $owner ? 'collect' : null,
            $toggle !== null ? 'toggle' : null,
            $view === 'code' ? 'wrap' : null,
            $view === 'code' ? 'numbers' : null,
            $owner && $paste->revision >= 2 ? 'history' : null,
            $viewer->canBookmark && $owner ? 'save' : null,
            $viewer->canCollect && $owner ? 'collect' : null,
            'about',
            $viewer->isStaff ? 'moderate' : null,
        ]));
        $last = array_values(array_filter([
            $viewer->canReport && ! $owner ? 'report' : null,
            $viewer->canDelete && ($owner || $paste->ownerId === null) ? 'delete' : null,
        ]));

        return new self($row, $menu, $last, $toggle);
    }

    /** @return 'code'|'text'|null */
    public static function toggle(PasteMeta $paste, ?Document $document, string $view): ?string
    {
        if ($view === 'code') {
            return 'text';
        }
        if ($paste->encrypted || $paste->display === 'code') {
            return 'code';
        }
        if ($document === null) {
            return null;
        }
        $codeFound = ($paste->display === 'auto' && in_array($document->kind->value, self::CODE_KINDS, true))
            || ($paste->display === 'text' && $document->codeLang !== 'text');

        return $codeFound ? 'code' : null;
    }

    public function has(string $action): bool
    {
        return in_array($action, $this->row, true) || in_array($action, $this->menu, true) || in_array($action, $this->last, true);
    }
}

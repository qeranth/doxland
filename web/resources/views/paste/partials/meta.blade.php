@use('App\Core\Data\Intel\Document')
@use('App\View\Components\Name')
@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\When')
@use('Illuminate\Support\HtmlString')
@php
    $metaDoc = isset($document) && $document instanceof Document ? $document : null;
    $metaKind = $metaDoc?->kind->value ?? $paste->kind?->value;
    $metaMinutes = $metaDoc !== null ? intdiv($metaDoc->stats->readingSeconds + 59, 60) : 0;
    $metaLines = $metaDoc?->stats->lines ?? $paste->lineCount;
    $metaKeep = $paste->encrypted ? ' data-keep-fragment' : '';
    $metaOwner = NameRef::from($paste->ownerRef ?? null, $paste->ownerName, $paste->ownerRank);
    $metaItems = [
        $metaOwner !== null ? Name::html($metaOwner) : __('public.meta.by_anonymous'),
        When::html($paste->createdAt, false, true),
    ];
    if (! $paste->encrypted) {
        $metaItems[] = in_array($metaKind, ['text', 'mixed', 'markdown'], true) && $metaMinutes >= 2
            ? trans_choice('public.meta.reading', $metaMinutes, ['count' => Format::number($metaMinutes)])
            : trans_choice('public.meta.lines', $metaLines, ['count' => Format::number($metaLines)]);
    }
    if ($paste->revision > 1) {
        $metaItems[] = new HtmlString('<a href="'.e(route('paste.history', ['id' => $paste->id])).'"'.$metaKeep.'>'.e(__('public.meta.edited')).'</a>');
    }
    if ($paste->expiresAt !== null && $paste->expiresAt->getTimestamp() - now()->getTimestamp() <= 7 * 86400) {
        $metaItems[] = __('public.meta.deletes', ['when' => When::relative($paste->expiresAt, true)]);
    }
    if ($paste->viewsLeft !== null) {
        $metaItems[] = trans_choice('public.meta.views_left', $paste->viewsLeft, ['count' => Format::number($paste->viewsLeft)]);
    }
    if ($paste->encrypted) {
        $metaItems[] = __('public.meta.encrypted');
    }
    $metaPhotos = is_int($paste->photoCount ?? null) && $paste->photoCount > 0 ? $paste->photoCount : 0;
    if ($metaPhotos > 0) {
        $metaItems[] = $paste->encrypted
            ? new HtmlString('<span data-photos-count>'.e(__('public.meta.photos_protected')).'</span>')
            : trans_choice('public.meta.photos', $metaPhotos, ['count' => Format::number($metaPhotos)]);
    }
@endphp
<p class="meta paste-meta">
@foreach ($metaItems as $metaItem)
<span class="seg">{{ $loop->first ? '' : '· ' }}<bdi>{{ $metaItem }}</bdi></span>
@if ($loop->iteration === 2 && $paste->encrypted)
<span data-e2e-meta hidden></span>
@endif
@endforeach
</p>

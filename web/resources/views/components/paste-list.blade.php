@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\Reactions')
@inject('languageNames', 'App\View\LanguageNames')
@props(['pastes', 'show' => [], 'numbers' => [], 'snippets' => [], 'peek' => false, 'numbered' => false, 'compact' => false, 'label' => null])
@php
    $listUntitled = __('public.untitled');
    $listShow = is_array($show) ? $show : [];
@endphp
<ol @class(['plist', 'numbered' => $numbered === true, 'compact' => $compact === true]) @if (is_string($label)) aria-label="{{ $label }}" @endif>
@foreach ($pastes as $listPaste)
@php
    $listTitle = Format::title($listPaste);
    $listKind = $listPaste->encrypted ? null : $listPaste->kind?->value;
    $listReactions = in_array('reactions', $listShow, true) ? Reactions::counts($numbers['reactions'][$listPaste->id] ?? []) : [];
    $listOwner = in_array('noauthor', $listShow, true) ? null : NameRef::from($listPaste->ownerRef ?? null, $listPaste->ownerName, $listPaste->ownerRank);
@endphp
<li{{ NameRef::rowClass($listOwner) }}>
@if ($numbered === true)
<span class="pos" aria-hidden="true">{{ Format::number((int) ($numbers['rank'][$listPaste->id] ?? $loop->iteration)) }}</span>
@endif
<a @class(['t', 'untitled' => $listTitle === $listUntitled]) href="{{ route('paste.show', ['id' => $listPaste->id]) }}" dir="auto" @if ($peek === true) data-peek="{{ $listPaste->id }}" @endif><bdi>{{ $listTitle }}</bdi></a>
<p class="m">
@unless (in_array('noauthor', $listShow, true))
<bdi>@if ($listOwner !== null)<x-name :user="$listOwner" context="list" />@else{{ __('public.meta.by_anonymous') }}@endif</bdi>
@endunless
<bdi><x-when :at="$listPaste->createdAt" /></bdi>
@if (! $listPaste->encrypted)
<bdi>{{ trans_choice('public.meta.lines', $listPaste->lineCount, ['count' => Format::number($listPaste->lineCount)]) }}</bdi>
@endif
@if (is_int($listPaste->photoCount ?? null) && $listPaste->photoCount > 0)
<bdi>{{ $listPaste->encrypted ? __('public.meta.photos_protected') : trans_choice('public.meta.photos', $listPaste->photoCount, ['count' => Format::number($listPaste->photoCount)]) }}</bdi>
@endif
@if ($listPaste->commentCount > 0)
<bdi>{{ trans_choice('public.meta.comments', $listPaste->commentCount, ['count' => Format::number($listPaste->commentCount)]) }}</bdi>
@endif
@if ($listKind === 'code')
<bdi>{{ __('public.kinds.code') }} · {{ $languageNames->name($listPaste->syntax) }}</bdi>
@elseif ($listKind !== null && $listKind !== 'text')
<bdi>{{ __('public.kinds.'.$listKind) }}</bdi>
@endif
@if (in_array('viewers', $listShow, true) && isset($numbers['viewers'][$listPaste->id]))
<bdi>{{ trans_choice('public.trending.people', (int) $numbers['viewers'][$listPaste->id], ['count' => Format::number((int) $numbers['viewers'][$listPaste->id])]) }}</bdi>
@endif
@if ($listReactions !== [])
<bdi dir="ltr">@foreach ($listReactions as $listCode => $listCount){{ $loop->first ? '' : '  ' }}{{ Reactions::GLYPHS[$listCode] }} {{ Format::number((int) $listCount) }}@endforeach</bdi>
@endif
@if (in_array('visibility', $listShow, true))
<bdi>{{ __('public.who.'.$listPaste->visibility) }}</bdi>
@endif
@if (in_array('status', $listShow, true) && $listPaste->status !== 'active')
<bdi class="state">{{ __('public.status.'.$listPaste->status) }}</bdi>
@endif
</p>
@isset($snippets[$listPaste->id])
<p class="snip" dir="auto"><bdi>{{ Format::snippet($snippets[$listPaste->id]) }}</bdi></p>
@endisset
</li>
@endforeach
</ol>

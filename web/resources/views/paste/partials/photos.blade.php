@use('App\View\Format')
@use('App\View\Photos')
@use('Illuminate\Support\HtmlString')
@php
    $phItems = Photos::items($photos ?? [], $paste->id);
    $phProtected = $paste->encrypted;
    $phTotal = count($phItems);
    $phCount = count(array_filter($phItems, static fn (array $item): bool => ! in_array($item['state'], ['blocked', 'removed'], true)));
    $phHeading = $phProtected || $paste->sizeBytes > 0;
    $phAlt = static fn (array $item, int $n): string => $item['alt'] !== '' ? $item['alt'] : __('public.photos.alt_default', ['n' => Format::number($n), 'count' => Format::number(max(1, $phCount))]);
    $phIsland = ($photosIsland ?? null) instanceof HtmlString ? $photosIsland : null;
    $phEager = Photos::firstRow($phTotal);
    $phHigh = ! $phProtected && $paste->lineCount < Photos::SHORT_PASTE_LINES;
    $phCollapsed = $phTotal > Photos::SHOWN;
    $phCaption = $phTotal === 1 && ! $phItems[0]['protected'] && $phItems[0]['alt'] !== '' ? $phItems[0]['alt'] : null;
@endphp
@if ($phTotal > 0)
<section class="ph-block" id="photos" aria-labelledby="photos-title">
<h3 id="photos-title" @class(['sr-only' => ! $phHeading])>{{ $phProtected ? __('public.photos.title') : __('public.photos.title_count', ['count' => Format::number($phCount)]) }}</h3>
@if ($phProtected)
<noscript><p class="hint">{{ __('public.photos.nojs') }}</p></noscript>
<p class="hint ph-locked" data-photos-locked hidden>{{ __('public.photos.locked_line') }}</p>
@endif
<ol class="ph-grid {{ Photos::countClass($phTotal) }}" id="ph-grid" data-count="{{ $phTotal }}" data-world="{{ $phProtected ? 'e2e' : 'public' }}" @if ($phProtected) data-slots="{{ $phTotal }}" data-unreadable="{{ __('public.photos.unreadable') }}" @endif @if ($phCollapsed) data-collapsed @endif>
@foreach ($phItems as $phItem)
@php
    $phSrc = Photos::fallback($phItem['src']);
    $phSrcset = $phSrc !== null ? Photos::srcset($phItem['set']) : '';
@endphp
<li class="ph-cell" data-pos="{{ $loop->index }}">
@if ($phItem['protected'])
<button type="button" class="ph-view" data-att="{{ $phItem['att'] }}" aria-label="{{ $phAlt($phItem, $loop->iteration) }}" disabled><span class="ph-ph" aria-hidden="true"></span></button>
@elseif ($phSrc !== null)
<button type="button" class="ph-view" data-att="{{ $phItem['att'] }}" aria-label="{{ $phAlt($phItem, $loop->iteration) }}" @if ($phTotal === 1 && Photos::aspect($phItem['w'], $phItem['h']) !== null) data-ar="{{ Photos::aspect($phItem['w'], $phItem['h']) }}" @endif><span class="ph-ph" aria-hidden="true"></span><img src="{{ $phSrc }}" @if ($phSrcset !== '') srcset="{{ $phSrcset }}" sizes="{{ Photos::sizes($phTotal, $loop->index) }}" @endif @if ($phItem['w'] > 0 && $phItem['h'] > 0) width="{{ $phItem['w'] }}" height="{{ $phItem['h'] }}" @endif alt="{{ $phAlt($phItem, $loop->iteration) }}" @if ($loop->index >= $phEager) loading="lazy" @elseif ($loop->first && $phHigh) fetchpriority="high" @endif decoding="async"></button>
@if ($phItem['state'] === 'pending')
<p class="ph-note meta">{{ __('public.photos.checking_owner') }}</p>
@elseif ($phItem['state'] === 'review')
<p class="ph-note meta">{{ __('public.photos.review') }}</p>
@endif
@elseif (in_array($phItem['state'], ['blocked', 'removed'], true))
<p class="ph-panel tag-danger">{{ __('public.photos.blocked') }}</p>
@else
<p class="ph-panel meta">{{ __('public.photos.checking') }}</p>
@endif
</li>
@endforeach
</ol>
@if ($phCaption !== null)
<p class="ph-caption" dir="auto">{{ $phCaption }}</p>
@endif
@if ($phCollapsed)
<p class="ph-more"><button type="button" class="linkish" aria-controls="ph-grid" data-photos-all>[&nbsp;{{ __('public.photos.show_all', ['count' => Format::number($phTotal)]) }}&nbsp;]</button></p>
@endif
@if ($phIsland !== null)
<script type="application/json" id="doxland-photos">{{ $phIsland }}</script>
@endif
</section>
@endif

@use('App\View\Components\Name')
@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\When')
@extends('layouts.site')
@php
    $collectionTitle = Format::cleanTitle($collection->title);
    $collectionOwner = NameRef::from($collection->ownerRef ?? null, $collection->ownerName, $collection->ownerRank);
@endphp

@section('title', $collectionTitle)
@if ($noindex)
@section('robots', 'noindex, nofollow')
@endif

@if ($feedUrl !== null)
@push('head')
<link rel="alternate" type="application/atom+xml" title="{{ __('public.collections.feed', ['title' => $collectionTitle]) }}" href="{{ $feedUrl }}">
@endpush
@endif

@section('content')
@if ($collection->status === 'hidden')
<x-notice type="info">{{ __('public.collections.hidden') }}</x-notice>
@endif
<h2><bdi>{{ $collectionTitle }}</bdi></h2>
<p class="meta"><bdi>{{ Format::rich('public.collections.by', ['name' => $collectionOwner !== null ? Name::html($collectionOwner) : $collection->ownerName]) }}</bdi> · <bdi>{{ trans_choice('public.collections.items_count', $collection->items, ['count' => Format::number($collection->items)]) }}</bdi> · <bdi>{{ __('public.collections.updated', ['when' => When::relative($collection->updatedAt)]) }}</bdi>@if ($collection->visibility !== 'public') · <bdi>{{ __('public.who.'.$collection->visibility) }}</bdi>@endif</p>
@if ($collection->description !== '')
<div class="desc" dir="auto">{{ $collection->description }}</div>
@endif
<div class="actions">
@if ($page->isOwner)
<a href="{{ route('account.collections.show', ['id' => $collection->id]) }}">[&nbsp;{{ __('public.collections.manage') }}&nbsp;]</a>
@endif
@if ($page->canReport && ! $page->isOwner)
<a href="{{ route('collection.report', ['id' => $collection->id]) }}">[&nbsp;{{ __('public.actions.report') }}&nbsp;]</a>
@endif
@if ($feedUrl !== null)
<a href="{{ $feedUrl }}" title="{{ __('common.lists.feed_title') }}">[&nbsp;{{ __('common.lists.feed') }}&nbsp;]</a>
@endif
</div>
@if ($items === [])
<x-empty :text="__('public.collections.empty')" />
@else
<ol class="plist numbered" start="{{ $items[0]->position }}">
@foreach ($items as $item)
<li>
<span class="pos" aria-hidden="true">{{ Format::number($item->position) }}</span>
@if ($item->paste !== null)
<a class="t" href="{{ route('paste.show', ['id' => $item->paste->id]) }}" dir="auto"><bdi>{{ Format::title($item->paste) }}</bdi></a>
<p class="m"><bdi>@if ($item->paste->ownerName !== null)<x-name :user="$item->paste->ownerRef ?? null" :name="$item->paste->ownerName" :rank="$item->paste->ownerRank" />@else{{ __('public.meta.by_anonymous') }}@endif</bdi> <bdi><x-when :at="$item->paste->createdAt" /></bdi>@if ($item->paste->visibility !== 'public') <bdi>{{ __('public.who.'.$item->paste->visibility) }}</bdi>@endif</p>
@else
<p class="t untitled">{{ __('public.collections.unavailable') }}</p>
@endif
@if ($item->note !== '')
<p class="snip" dir="auto"><bdi>{{ $item->note }}</bdi></p>
@endif
</li>
@endforeach
</ol>
@endif
@include('collection.partials.pager', ['previous' => $previous, 'next' => $next])
@endsection

@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('public.collections.user_title', ['name' => $profile->username]))

@section('content')
<h2>{{ __('public.collections.user_title', ['name' => $profile->username]) }}</h2>
<p class="share-title"><a href="{{ route('user.show', ['username' => $profile->username]) }}">[&nbsp;{{ __('public.collections.user_pastes', ['name' => $profile->username]) }}&nbsp;]</a></p>
@if ($collections === [])
<x-empty :text="__('public.collections.none')" />
@else
<ol class="plist">
@foreach ($collections as $collection)
<li>
<a class="t" href="{{ route('collection.show', ['id' => $collection->id]) }}" dir="auto"><bdi>{{ Format::cleanTitle($collection->title) }}</bdi></a>
<p class="m"><bdi>{{ trans_choice('public.collections.items_count', $collection->items, ['count' => Format::number($collection->items)]) }}</bdi> <bdi>{{ __('public.collections.updated', ['when' => When::relative($collection->updatedAt)]) }}</bdi></p>
</li>
@endforeach
</ol>
@endif
<x-pager :next="$next" :first="$isFirst ? null : route('user.collections', ['username' => $profile->username])" />
@endsection

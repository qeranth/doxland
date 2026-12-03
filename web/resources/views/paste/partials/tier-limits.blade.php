@use('App\View\Format')
@php
    $limit = $fieldsMeta['content']['limit'] ?? null;
    $allowed = $fieldsMeta['expiry']['allowed'] ?? null;
@endphp
@if (is_int($limit) && $limit > 0)
<x-notice type="error">{{ __('public.new.errors.content_limit', ['limit' => Format::bytes($limit)]) }} <a href="{{ url('/ranks') }}">[&nbsp;{{ __('public.new.errors.ranks') }}&nbsp;]</a></x-notice>
@endif
@if (is_array($allowed))
<x-notice type="error">{{ __('public.new.errors.expiry_rank') }} <a href="{{ url('/ranks') }}">[&nbsp;{{ __('public.new.errors.ranks') }}&nbsp;]</a></x-notice>
@endif

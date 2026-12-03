@if ($previous !== null || $next !== null)
<nav class="pager" aria-label="{{ __('common.pager.label') }}">
@if ($previous !== null)
<a href="{{ $previous }}" rel="prev">[&nbsp;{{ __('common.lists.previous') }}&nbsp;]</a>
@endif
@if ($next !== null)
<a href="{{ $next }}" rel="next">[&nbsp;{{ __('common.lists.next') }}&nbsp;]</a>
@endif
</nav>
@endif

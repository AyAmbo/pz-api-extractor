// Paginate Sphinx search results to prevent DOM overload
document.addEventListener('DOMContentLoaded', function() {
  var PAGE_SIZE = 50;
  var paginated = false;

  function paginateResults() {
    if (paginated) return;

    var resultsList = document.querySelector('#search-results .search');
    if (!resultsList) return;

    var items = resultsList.querySelectorAll('li');
    if (items.length === 0) return;

    paginated = true;
    if (observer) observer.disconnect();

    if (items.length <= PAGE_SIZE) {
      var count = document.createElement('p');
      count.style.cssText = 'color:#a1a1aa;font-size:0.85em;margin-bottom:1em;';
      count.textContent = items.length + ' results found.';
      resultsList.parentNode.insertBefore(count, resultsList);
      return;
    }

    var shown = PAGE_SIZE;

    // Hide items beyond first page
    for (var i = PAGE_SIZE; i < items.length; i++) {
      items[i].style.display = 'none';
    }

    // Add result count
    var count = document.createElement('p');
    count.style.cssText = 'color:#a1a1aa;font-size:0.85em;margin-bottom:1em;';
    count.textContent = items.length + ' results found. Showing first ' + PAGE_SIZE + '.';
    resultsList.parentNode.insertBefore(count, resultsList);

    // Add "Show more" button
    var btn = document.createElement('button');
    btn.textContent = 'Show more results (' + (items.length - shown) + ' remaining)';
    btn.style.cssText = 'display:block;margin:1em auto;padding:8px 16px;background:#8b5cf6;color:#fff;border:none;border-radius:6px;cursor:pointer;font-size:14px;';
    btn.onclick = function() {
      var end = Math.min(shown + PAGE_SIZE, items.length);
      for (var i = shown; i < end; i++) {
        items[i].style.display = '';
      }
      shown = end;
      if (shown >= items.length) {
        btn.remove();
        count.textContent = items.length + ' results found.';
      } else {
        btn.textContent = 'Show more results (' + (items.length - shown) + ' remaining)';
        count.textContent = items.length + ' results found. Showing ' + shown + ' of ' + items.length + '.';
      }
    };
    resultsList.parentNode.appendChild(btn);
  }

  // Watch for search results to appear (fires once then disconnects)
  var observer = new MutationObserver(function() {
    var results = document.querySelector('#search-results .search');
    if (results && results.children.length > 0) {
      setTimeout(paginateResults, 200);
    }
  });

  var target = document.getElementById('search-results');
  if (target) {
    observer.observe(target, { childList: true, subtree: true });
  }
});

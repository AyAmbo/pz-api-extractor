project = 'Project Zomboid API'
copyright = '2026, Project Modzboid'
author = 'Project Modzboid'
version = 'B42.15.2'

extensions = [
    'sphinx_rtd_theme',
    'sphinx_copybutton',
]

html_theme = 'sphinx_rtd_theme'
html_theme_options = {
    'navigation_depth': 3,
    'collapse_navigation': True,
    'style_external_links': True,
    'logo_only': False,
    'prev_next_buttons_location': 'both',
}

templates_path = ['_templates']
html_static_path = ['_static']
html_css_files = ['custom.css']
html_js_files = ['search-pagination.js']
html_show_sourcelink = False
html_title = 'PZ API Reference'

# Performance: parallel reads for 4000+ documents
numfig = False
smartquotes = False

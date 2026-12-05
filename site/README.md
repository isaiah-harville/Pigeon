# site

The static website for Pigeon: the home page, support, and the privacy policy.

## Local preview

Open `index.html` in a browser, or serve this directory with any static file
server.

## Container

Build and run the site's image from this directory:

```sh
docker build -f deploy/Dockerfile -t pigeon-website .
docker run --rm -p 8080:8080 pigeon-website
```

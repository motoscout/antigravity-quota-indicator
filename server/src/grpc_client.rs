use std::str::FromStr;
use std::time::Duration;

use bytes::{Buf, BufMut};
use tonic::client::Grpc;
use tonic::codegen::Bytes;
use tonic::transport::Channel;
use tonic::Request;

use crate::quota::RetrieveUserQuotaSummaryResponse;

pub struct QuotaGrpcClient {
    client: Grpc<Channel>,
    csrf_token: String,
}

impl QuotaGrpcClient {
    pub async fn connect(
        address: &str,
        csrf_token: String,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let trimmed = address.trim();
        let addr = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else {
            format!("http://{}", trimmed)
        };

        let channel = Channel::from_shared(addr)?
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(2))
            .connect()
            .await?;

        Ok(Self {
            client: Grpc::new(channel),
            csrf_token,
        })
    }

    pub async fn retrieve_quota_summary(
        &mut self,
    ) -> Result<RetrieveUserQuotaSummaryResponse, Box<dyn std::error::Error + Send + Sync>> {
        let mut req = Request::new(Bytes::from_static(&[]));
        req.metadata_mut().insert(
            "x-codeium-csrf-token",
            tonic::metadata::MetadataValue::try_from(&self.csrf_token)?,
        );

        let path = http::uri::PathAndQuery::from_str(
            "/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary",
        )?;

        self.client.ready().await?;
        let resp = self.client.unary(req, path, RawCodec).await?;
        let bytes: Bytes = resp.into_inner();
        let decoded = <RetrieveUserQuotaSummaryResponse as prost::Message>::decode(bytes)?;
        Ok(decoded)
    }
}

#[derive(Debug, Clone, Copy)]
struct RawCodec;

impl tonic::codec::Codec for RawCodec {
    type Encode = Bytes;
    type Decode = Bytes;
    type Encoder = RawEncoder;
    type Decoder = RawDecoder;
    fn encoder(&mut self) -> Self::Encoder {
        RawEncoder
    }
    fn decoder(&mut self) -> Self::Decoder {
        RawDecoder
    }
}

struct RawEncoder;
impl tonic::codec::Encoder for RawEncoder {
    type Item = Bytes;
    type Error = tonic::Status;
    fn encode(
        &mut self,
        item: Self::Item,
        dst: &mut tonic::codec::EncodeBuf<'_>,
    ) -> Result<(), Self::Error> {
        dst.put(item);
        Ok(())
    }
}

struct RawDecoder;
impl tonic::codec::Decoder for RawDecoder {
    type Item = Bytes;
    type Error = tonic::Status;
    fn decode(
        &mut self,
        src: &mut tonic::codec::DecodeBuf<'_>,
    ) -> Result<Option<Self::Item>, Self::Error> {
        if !src.has_remaining() {
            return Ok(None);
        }
        let len = src.remaining();
        Ok(Some(src.copy_to_bytes(len)))
    }
}
